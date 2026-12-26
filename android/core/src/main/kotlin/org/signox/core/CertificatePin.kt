package org.signox.core

import java.security.KeyStore
import java.security.MessageDigest
import java.security.cert.Certificate
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
import javax.net.ssl.HttpsURLConnection
import javax.net.ssl.SSLContext
import javax.net.ssl.TrustManagerFactory
import javax.net.ssl.X509TrustManager

/** The certificate is not trusted; [fingerprint] lets a person decide. */
class UntrustedCertificateException(val fingerprint: String, cause: Throwable) : CertificateException(cause)

/** Finds the reason inside the exceptions that the TLS stack wraps around it. */
fun Throwable.untrustedCertificate(): UntrustedCertificateException? =
    generateSequence(this) { it.cause }.take(10).filterIsInstance<UntrustedCertificateException>().firstOrNull()

/**
 * Accepts certificates that the platform trusts, plus the single certificate
 * whose SHA-256 fingerprint a person confirmed on this device. This makes TLS
 * usable with a self-signed certificate in a local network.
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
            matches(session.peerCertificates.firstOrNull()) || default.verify(host, session)
        }
    }

    private fun matches(certificate: Certificate?) =
        pin != null && certificate != null && fingerprint(certificate) == pin

    private val trust = object : X509TrustManager {
        override fun checkServerTrusted(chain: Array<X509Certificate>, authType: String) {
            if (matches(chain.firstOrNull())) return
            try {
                platform.checkServerTrusted(chain, authType)
            } catch (e: CertificateException) {
                throw UntrustedCertificateException(chain.firstOrNull()?.let(::fingerprint).orEmpty(), e)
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
