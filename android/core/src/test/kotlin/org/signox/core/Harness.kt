package org.signox.core

import java.io.File
import java.io.InputStream
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.URI
import java.net.http.HttpClient
import java.net.http.HttpRequest
import java.net.http.HttpResponse
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.fail

fun fixture(name: String) = File(System.getenv("SIGNOX_TESTDATA"), "media/$name")

fun await(what: String, seconds: Int = 20, condition: () -> Boolean) {
    val end = System.nanoTime() + seconds * 1_000_000_000L
    while (!condition()) {
        if (System.nanoTime() > end) fail("timed out: $what")
        Thread.sleep(20)
    }
}

/** The real CMS binary in its own data directory, driven like the dashboard. */
class Cms(private val dir: File, private val tls: Pair<File, File>? = null) : AutoCloseable {
    var port: Int = 0
        private set
    val url: String get() = if (tls != null) "https://localhost:$port" else "http://127.0.0.1:$port"
    private var process: Process? = null
    private val http = HttpClient.newHttpClient()
    private var cookie = ""

    fun start() {
        val log = File(dir, "cms.log")
        val builder = ProcessBuilder(System.getenv("SIGNOX_SERVER_BINARY"))
            .redirectErrorStream(true).redirectOutput(log)
        builder.environment().keys.removeIf { it.startsWith("SIGNOX_") }
        builder.environment() += mapOf(
            "SIGNOX_LISTEN" to "127.0.0.1:$port", "SIGNOX_DATA_DIR" to File(dir, "data").path,
            "SIGNOX_ADMIN_PASSWORD" to PASSWORD, "SIGNOX_MIN_FREE_MB" to "1",
            "SIGNOX_HEALTH_PORT" to "0", "SIGNOX_LOG" to "info", "SIGNOX_FFMPEG" to "off",
        )
        tls?.let { (cert, key) ->
            builder.environment() += mapOf("SIGNOX_TLS_CERT" to cert.path, "SIGNOX_TLS_KEY" to key.path)
        }
        process = builder.start()
        // Never probe another service on a port freed before our CMS bound it.
        // The child reserves its own port and reuses it on a simulated restart.
        val listening = Regex("""listening on https?://127\.0\.0\.1:(\d+)""")
        await("the CMS starts") {
            check(process!!.isAlive) { "CMS exited before binding its test port" }
            val bound = listening.find(log.readText())?.groupValues?.get(1)?.toInt() ?: return@await false
            check(bound > 0 && (port == 0 || port == bound))
            port = bound
            true
        }
        if (cookie.isEmpty() && tls == null) {
            val body = JSONObject().put("username", "admin").put("password", PASSWORD)
            val reply = send("POST", "/api/session", HttpRequest.BodyPublishers.ofString(body.toString()))
            cookie = reply.headers().firstValue("set-cookie").get().substringBefore(';')
        }
    }

    /** Like pulling the plug: no graceful shutdown. */
    fun kill() {
        process?.destroyForcibly()?.waitFor(10, TimeUnit.SECONDS)
        process = null
    }

    override fun close() = kill()

    private fun send(method: String, path: String, body: HttpRequest.BodyPublisher): HttpResponse<String> {
        val request = HttpRequest.newBuilder(URI(url + path)).method(method, body)
            .header("x-signox-request", "1").header("content-type", "application/json")
        if (cookie.isNotEmpty()) request.header("cookie", cookie)
        val reply = http.send(request.build(), HttpResponse.BodyHandlers.ofString())
        check(reply.statusCode() < 300) { "$method $path: ${reply.statusCode()} ${reply.body()}" }
        return reply
    }

    fun call(method: String, path: String, body: JSONObject? = null): String =
        send(method, path, body?.let { HttpRequest.BodyPublishers.ofString(it.toString()) } ?: HttpRequest.BodyPublishers.noBody()).body()

    /** Offers [data] to the players as their app and returns its SHA-256. */
    fun offerApp(data: ByteArray): String =
        JSONObject(send("PUT", "/api/player-app?name=test.apk", HttpRequest.BodyPublishers.ofByteArray(data)).body()).getString("sha256")

    fun upload(file: File): Long =
        JSONObject(send("POST", "/api/media?name=${file.name}", HttpRequest.BodyPublishers.ofFile(file.toPath())).body()).getLong("id")

    private fun playlistBody(name: String, media: List<Long>) = JSONObject().put("name", name)
        .put("items", JSONArray(media.map { JSONObject().put("media_id", it) }))

    fun playlist(name: String, vararg media: Long): Long =
        JSONObject(call("POST", "/api/playlists", playlistBody(name, media.toList()))).getLong("id")

    fun change(playlist: Long, name: String, vararg media: Long) =
        call("PUT", "/api/playlists/$playlist", playlistBody(name, media.toList()))

    fun default(playlist: Long?) = call(
        "PUT", "/api/settings",
        JSONObject().put("timezone", "UTC").put("default_playlist_id", playlist ?: JSONObject.NULL),
    )

    fun scheduleOnce(playlist: Long, start: String, end: String, priority: Int = 50) = call(
        "POST", "/api/schedules",
        JSONObject().put("name", "S").put("playlist_id", playlist).put("priority", priority).put("enabled", true)
            .put("all_devices", true).put("rule", JSONObject().put("kind", "once").put("start", start).put("end", end)),
    )

    fun pair(code: String): Long =
        JSONObject(call("POST", "/api/devices/pair", JSONObject().put("code", code).put("name", "TV"))).getLong("id")

    fun device(id: Long) = JSONObject(call("GET", "/api/devices/$id"))

    companion object {
        const val PASSWORD = "end-to-end-test-password"
    }
}

/** Forwards to the CMS and can cut connections like a bad network. */
class Network(private val target: Int) : AutoCloseable {
    private val server = ServerSocket(0, 50, InetAddress.getLoopbackAddress())
    private val sockets = CopyOnWriteArrayList<Socket>()
    val url = "http://localhost:${server.localPort}"

    /** Connections end after this many bytes from the CMS. */
    @Volatile
    var cutAfter = Long.MAX_VALUE

    @Volatile
    var connected = true
        set(value) {
            field = value
            if (!value) sockets.forEach(Socket::close)
        }

    /** Bytes that reached the player. */
    @Volatile
    var delivered = 0L

    init {
        thread(isDaemon = true) {
            try {
                while (true) handle(server.accept())
            } catch (_: java.io.IOException) {
            }
        }
    }

    private fun handle(client: Socket) {
        if (!connected) return client.close()
        val upstream = try {
            Socket(InetAddress.getLoopbackAddress(), target)
        } catch (_: java.io.IOException) {
            return client.close()
        }
        sockets += listOf(client, upstream)
        fun pump(from: Socket, to: Socket, limit: () -> Long, count: Boolean) = thread(isDaemon = true) {
            try {
                val buffer = ByteArray(4096)
                var total = 0L
                val input: InputStream = from.getInputStream()
                while (true) {
                    val n = input.read(buffer)
                    if (n < 0 || total + n > limit()) break
                    to.getOutputStream().write(buffer, 0, n)
                    total += n
                    if (count) synchronized(this) { delivered += n }
                }
            } catch (_: java.io.IOException) {
            } finally {
                from.close()
                to.close()
            }
        }
        pump(client, upstream, { Long.MAX_VALUE }, false)
        pump(upstream, client, { cutAfter }, true)
    }

    override fun close() {
        connected = false
        server.close()
    }
}

/** A player without a screen: everything except the Android user interface. */
class HeadlessPlayer(private val dir: File, free: () -> Long = { Long.MAX_VALUE }) : Agent.Listener, AutoCloseable {
    val state = StateStore(File(dir, "state"))
    val store = MediaStore(File(dir, "media"), 0, free)
    val phases = CopyOnWriteArrayList<Phase>()
    val errors = CopyOnWriteArrayList<String>()

    @Volatile
    var contentChanges = 0
    val agent = Agent(
        state, store, DeviceInfo("Test player", "test", "JVM"), this,
        Agent.Timing(longPollSeconds = 20, pairingPollMs = 50, reportMs = 500, firstRetryMs = 50, lastRetryMs = 200),
        AppUpdates(MediaStore(File(dir, "update"), 0, free), { installedApp }, { file -> install(file) }),
    )

    /** The build that this player claims to run, and what it was asked to install. */
    @Volatile
    var installedApp: String? = "0".repeat(64)
    val installs = CopyOnWriteArrayList<ByteArray>()

    @Volatile
    var install: (File) -> Unit = { installs += it.readBytes() }

    override fun onPhase(phase: Phase) {
        phases += phase
    }

    override fun onContent() {
        contentChanges++
    }

    override fun onSync(state: SyncState) {
        state.error?.let(errors::add)
    }

    fun pairWith(cms: Cms, url: String = cms.url): Long {
        agent.connect(url, null)
        agent.start()
        await("a pairing code") { (agent.phase as? Phase.Pairing)?.code != null }
        val id = cms.pair((agent.phase as Phase.Pairing).code!!)
        await("the pairing completes") { agent.phase == Phase.Ready && agent.active != null }
        return id
    }

    /** Names of the files that would play at this time. */
    fun playing(at: Long = System.currentTimeMillis()): List<String> =
        agent.active?.select(at, store)?.clips.orEmpty().map { it.media.name }

    override fun close() = agent.stop()
}
