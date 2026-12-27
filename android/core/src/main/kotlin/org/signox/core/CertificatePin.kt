package org.signox.core

import java.security.KeyStore
import java.security.MessageDigest
import java.security.cert.Certificate
import java.security.cert.CertificateException
import java.security.cert.CertificateExpiredException
import java.security.cert.CertificateNotYetValidException
import java.security.cert.X509Certificate
import java.util.Date
import javax.net.ssl.HttpsURLConnection
import javax.net.ssl.SSLContext
import javax.net.ssl.TrustManagerFactory
import javax.net.ssl.X509TrustManager

/** The certificate is not trusted; [fingerprint] lets a person decide. */
class UntrustedCertificateException(val fingerprint: String, cause: Throwable) : CertificateException(cause)

/** The confirmed certificate is outside its dates, or this device's clock is wrong. */
class CertificateDateException(message: String, cause: Throwable) : CertificateException(message, cause)

/** What to tell a person, without the wrapping of the TLS stack. */
fun Throwable.explanation(): String =
    generateSequence(this) { it.cause }.take(10).filterIsInstance<CertificateDateException>().firstOrNull()?.message
        ?: message ?: javaClass.simpleName

/** Finds the reason inside the exceptions that the TLS stack wraps around it. */
fun Throwable.untrustedCertificate(): UntrustedCertificateException? =
    generateSequence(this) { it.cause }.take(10).filterIsInstance<UntrustedCertificateException>().firstOrNull()

/**
 * With no pin, use platform trust and name checks. After explicit confirmation
 * require the current, matching leaf certificate, including on session reuse.
 */
internal class CertificatePin private constructor(private val pin: String?) {
    private val sockets by lazy {
        SSLContext.getInstance("TLS").apply { init(null, arrayOf(trust), null) }.socketFactory
    }

    fun applyTo(connection: HttpsURLConnection) {
        val default = connection.hostnameVerifier
        connection.sslSocketFactory = sockets
        connection.setHostnameVerifier { host, session ->
            // The pin identifies the server better than its name would.
            if (pin == null) default.verify(host, session) else matches(session.peerCertificates.firstOrNull())
        }
    }

    private fun matches(certificate: Certificate?) =
        pin != null && certificate != null && fingerprint(certificate) == pin

    // XML network security config cannot express an operator-confirmed,
    // per-installation fingerprint or report the rejected cert to the setup
    // screen. TlsTest exercises rejection, explicit approval and pin changes.
    @Suppress("CustomX509TrustManager")
    private val trust = object : X509TrustManager {
        override fun checkServerTrusted(chain: Array<X509Certificate>, authType: String) {
            val leaf = chain.firstOrNull() ?: throw CertificateException("The server did not present a certificate")
            if (pin != null) {
                if (!matches(leaf)) {
                    throw UntrustedCertificateException(fingerprint(leaf), CertificateException("The certificate changed"))
                }
                try {
                    leaf.checkValidity(clock())
                } catch (e: CertificateNotYetValidException) {
                    throw CertificateDateException("The server's certificate is not valid yet. Check the date and time of this device.", e)
                } catch (e: CertificateExpiredException) {
                    throw CertificateDateException("The server's certificate has expired. Renew it, or correct the date and time of this device.", e)
                }
                return
            }
            try {
                platform.checkServerTrusted(chain, authType)
            } catch (e: CertificateException) {
                throw UntrustedCertificateException(fingerprint(leaf), e)
            }
        }

        override fun checkClientTrusted(chain: Array<X509Certificate>, authType: String) =
            throw CertificateException("not a server")

        override fun getAcceptedIssuers(): Array<X509Certificate> = platform.acceptedIssuers
    }

    companion object {
        // The player talks to one CMS. Keep session resumption available for
        // its retries, without accumulating trust settings for old servers.
        private var current = CertificatePin(null)

        /** Replaced by tests. */
        internal var clock: () -> Date = ::Date

        @Synchronized
        fun forPin(pin: String?): CertificatePin {
            if (current.pin != pin) current = CertificatePin(pin)
            return current
        }

        private val platform: X509TrustManager by lazy {
            TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm())
                .apply { init(null as KeyStore?) }
                .trustManagers.filterIsInstance<X509TrustManager>().first()
        }

        fun fingerprint(certificate: Certificate): String =
            MessageDigest.getInstance("SHA-256").digest(certificate.encoded).joinToString(":") { "%02X".format(it) }
    }
}
