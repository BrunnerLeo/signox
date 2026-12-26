package org.signox.core

import java.io.IOException
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.URI
import java.net.URISyntaxException
import javax.net.ssl.HttpsURLConnection
import org.json.JSONException
import org.json.JSONObject

/** The server answered, but with an error. */
class ServerException(val status: Int, val code: String, message: String) : IOException(message)

class PairingOffer(val code: String, val secret: String, val expiresInMs: Long)

enum class PairingState { PENDING, PAIRED, EXPIRED }

/** The device API of one CMS. Uses only the HTTP client of the platform. */
class CmsClient(val baseUrl: String, private val pin: String? = null) {

    private fun open(path: String, token: String?, readTimeoutMs: Int = 30_000): HttpURLConnection {
        val connection = URI(baseUrl + path).toURL().openConnection() as HttpURLConnection
        if (connection is HttpsURLConnection) CertificatePin.forPin(pin).applyTo(connection)
        connection.connectTimeout = 10_000
        connection.readTimeout = readTimeoutMs
        connection.useCaches = false
        // Following a redirect could hand the credential to another server.
        connection.instanceFollowRedirects = false
        if (token != null) connection.setRequestProperty("Authorization", "Bearer $token")
        return connection
    }

    private fun HttpURLConnection.failure(): ServerException {
        val text = try {
            errorStream?.use { it.readNBytesCompat(16 * 1024).decodeToString() }.orEmpty()
        } catch (_: IOException) {
            ""
        }
        val error = try {
            JSONObject(text).getJSONObject("error")
        } catch (_: JSONException) {
            null
        }
        return ServerException(
            responseCode,
            error?.optString("code") ?: "unexpected",
            error?.optString("message") ?: "The server answered with status $responseCode",
        )
    }

    private fun <T> HttpURLConnection.read(vararg ok: Int, use: (HttpURLConnection) -> T): T {
        try {
            if (responseCode !in ok) throw failure()
            return use(this)
        } catch (e: JSONException) {
            throw IOException("The server sent an incomplete answer", e)
        } finally {
            disconnectIfBroken()
        }
    }

    // Connections with fully read bodies go back to the platform's pool.
    private fun HttpURLConnection.disconnectIfBroken() {
        try {
            if (responseCode >= 400) disconnect()
        } catch (_: IOException) {
            disconnect()
        }
    }

    private fun post(path: String, token: String?, body: JSONObject): HttpURLConnection {
        val data = body.toString().encodeToByteArray()
        return open(path, token).apply {
            requestMethod = "POST"
            doOutput = true
            setRequestProperty("Content-Type", "application/json")
            setFixedLengthStreamingMode(data.size)
            outputStream.use { it.write(data) }
        }
    }

    private fun HttpURLConnection.json(): JSONObject = try {
        JSONObject(inputStream.use { it.readNBytesCompat(MAX_JSON).decodeToString() })
    } catch (e: JSONException) {
        throw IOException("The server sent an unreadable answer", e)
    }

    /** Fails unless a Signox server answers at this address. */
    fun check() {
        open("/healthz", null).read(200) { c ->
            if (c.json().optString("status") != "ok") throw IOException("This is not a Signox server")
        }
    }

    fun startPairing(model: String): PairingOffer =
        post("/api/device/pairing", null, JSONObject().put("model", model)).read(201) { c ->
            val j = c.json()
            PairingOffer(j.getString("code"), j.getString("secret"), j.getLong("expires_in_ms"))
        }

    fun pollPairing(secret: String): PairingState =
        post("/api/device/pairing/poll", null, JSONObject().put("secret", secret)).read(200) { c ->
            when (c.json().optString("status")) {
                "paired" -> PairingState.PAIRED
                "pending" -> PairingState.PENDING
                "expired" -> PairingState.EXPIRED
                else -> throw IOException("The server sent an unknown pairing status")
            }
        }

    /** Returns null if [known] is still current after up to [waitSeconds]. */
    fun manifest(token: String, known: String?, waitSeconds: Int): Manifest? {
        val c = open("/api/device/manifest?wait=$waitSeconds", token, (waitSeconds + 20) * 1000)
        if (known != null) c.setRequestProperty("If-None-Match", "\"$known\"")
        return c.read(200, 304) {
            if (c.responseCode == 304) return@read null
            val revision = c.getHeaderField("ETag")?.trim('"') ?: throw IOException("The server sent no revision")
            val text = c.inputStream.use { it.readNBytesCompat(MAX_JSON).decodeToString() }
            try {
                Manifest.parse(revision, text, requireComplete = true)
            } catch (e: JSONException) {
                throw IOException("The server sent unreadable content", e)
            }
        }
    }

    /**
     * Streams a file from [offset]. [use] receives the position at which the
     * stream really starts, which is 0 if the server ignored the range.
     */
    fun download(token: String, mediaId: Long, offset: Long, use: (Long, InputStream) -> Unit) =
        stream("/api/device/media/$mediaId", token, offset, use)

    /** The build of the app that the manifest offers, like [download]. */
    fun downloadApp(token: String, offset: Long, use: (Long, InputStream) -> Unit) =
        stream("/api/device/app", token, offset, use)

    private fun stream(path: String, token: String, offset: Long, use: (Long, InputStream) -> Unit) {
        val c = open(path, token)
        c.setRequestProperty("Accept-Encoding", "identity")
        if (offset > 0) c.setRequestProperty("Range", "bytes=$offset-")
        var complete = false
        try {
            when (c.responseCode) {
                200 -> use(0, c.inputStream)
                206 -> {
                    val start = c.getHeaderField("Content-Range")?.removePrefix("bytes ")?.substringBefore('-')?.toLongOrNull()
                    if (start != offset) throw IOException("The server sent the wrong part of the file")
                    use(offset, c.inputStream)
                }
                else -> throw c.failure()
            }
            complete = true
        } finally {
            // Without this, closing would first read the rest of a large file.
            if (complete) c.inputStream.close() else c.disconnect()
        }
    }

    fun report(token: String, status: JSONObject) {
        post("/api/device/status", token, status).read(204) { }
    }

    companion object {
        private const val MAX_JSON = 16 * 1024 * 1024

        /**
         * Turns what a person types into a base URL: `signage.local` means
         * `http://signage.local:8080`. Returns null if that is impossible.
         */
        fun normalize(input: String): String? {
            val hasScheme = "://" in input
            val text = input.trim().trimEnd('/')
            if (text.isEmpty() || text.any(Char::isWhitespace)) return null
            val uri = try {
                URI(if (hasScheme) text else "http://$text")
            } catch (_: URISyntaxException) {
                return null
            }
            val scheme = uri.scheme?.lowercase()
            if (scheme != "http" && scheme != "https") return null
            val host = uri.host ?: return null
            if (uri.port != -1 && uri.port !in 1..65535) return null
            if (uri.userInfo != null || uri.query != null || uri.fragment != null) return null
            val port = when {
                uri.port != -1 -> ":${uri.port}"
                hasScheme -> ""
                else -> ":8080"
            }
            return "$scheme://${host.lowercase()}$port${uri.rawPath.orEmpty()}"
        }
    }
}

/** `InputStream.readNBytes` needs a newer Android version. */
private fun InputStream.readNBytesCompat(limit: Int): ByteArray {
    val out = java.io.ByteArrayOutputStream()
    val buffer = ByteArray(16 * 1024)
    while (true) {
        val n = read(buffer)
        if (n < 0) return out.toByteArray()
        if (out.size() + n > limit) throw IOException("The answer of the server is too large")
        out.write(buffer, 0, n)
    }
}
