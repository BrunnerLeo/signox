package org.signox.core

import com.sun.net.httpserver.HttpServer
import java.io.ByteArrayInputStream
import java.io.File
import java.io.IOException
import java.net.InetSocketAddress
import java.security.MessageDigest
import java.util.concurrent.CountDownLatch
import java.util.concurrent.FutureTask
import java.util.concurrent.TimeUnit
import org.json.JSONException
import org.json.JSONObject
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class StoresTest {
    @Test
    fun `the original CMS manifest still plays without optional update and menu fields`() {
        val data = File(System.getenv("SIGNOX_TESTDATA"), "device-v0.1.0.json").readText()
        val manifest = Manifest.parse(
            "original", JSONObject(data).getJSONObject("manifest").toString(), requireComplete = true,
        )
        assertNull(manifest.app)
        assertNull(manifest.menuPin)
        assertEquals(1L, manifest.defaultPlaylist)
        assertEquals(1L, manifest.schedules.single().playlistId)
        assertEquals(listOf(1L, 2L), manifest.playlists.getValue(1L).items.map { it.mediaId })
        assertEquals("red-2s.mp4", manifest.media.getValue(2L).name)
    }

    @get:Rule
    val temp = TemporaryFolder()

    private val data = ByteArray(300_000) { (it * 31 % 251).toByte() }
    private val media = mediaOf(1, data)
    private var free = Long.MAX_VALUE
    private val dir by lazy { temp.newFolder("media") }
    private val store by lazy { MediaStore(dir, reserveBytes = 1000) { free } }

    private fun mediaOf(id: Long, data: ByteArray) = Media(
        id, "file $id", true, "video/mp4", data.size.toLong(),
        MessageDigest.getInstance("SHA-256").digest(data).joinToString("") { "%02x".format(it) },
    )

    /** Serves [content] from the offset and records the offsets. */
    private val offsets = mutableListOf<Long>()
    private fun source(content: ByteArray, until: Int = content.size, ranges: Boolean = true):
        (Long, (Long, java.io.InputStream) -> Unit) -> Unit = { offset, consume ->
        offsets += offset
        val start = if (ranges) offset.toInt() else 0
        consume(start.toLong(), ByteArrayInputStream(content, start, until - start))
    }

    @Test
    fun `an interrupted download continues where it stopped`() {
        assertThrows(IOException::class.java) { store.download(media, source(data, until = 100_000)) }
        assertFalse("incomplete files are not usable", store.has(media))
        assertFalse(store.file(media).exists())
        store.download(media, source(data))
        assertEquals(listOf(0L, 100_000L), offsets)
        assertTrue(store.has(media))
        assertArrayEquals(data, store.file(media).readBytes())
    }

    @Test
    fun `a server without range support restarts the file`() {
        assertThrows(IOException::class.java) { store.download(media, source(data, until = 100_000)) }
        store.download(media, source(data, ranges = false))
        assertArrayEquals(data, store.file(media).readBytes())
    }

    @Test
    fun `a file that was complete before a crash only needs verification`() {
        File(dir, media.sha256 + ".part").writeBytes(data)
        store.download(media) { _, _ -> error("no request is needed") }
        assertTrue(store.has(media))
    }

    @Test
    fun `damaged downloads are discarded and start over`() {
        val damaged = data.clone().also { it[5]++ }
        assertThrows(CorruptDownloadException::class.java) { store.download(media, source(damaged)) }
        assertThrows(CorruptDownloadException::class.java) { store.download(media, source(data + data)) }
        assertEquals(0, dir.listFiles()!!.size)
        // Damage inside the part that is already on disk is noticed as well.
        File(dir, media.sha256 + ".part").writeBytes(damaged.copyOf(50_000))
        assertThrows(CorruptDownloadException::class.java) { store.download(media, source(data)) }
        store.download(media, source(data))
        assertTrue(store.has(media))
    }

    @Test
    fun `a full storage is reported before anything is written`() {
        free = 200_000
        assertThrows(StorageFullException::class.java) { store.download(media, source(data)) }
        assertTrue(offsets.isEmpty())
        // What is already there counts.
        File(dir, media.sha256 + ".part").writeBytes(data.copyOf(150_000))
        store.download(media, source(data))
    }

    @Test
    fun `an unreadable path is not mistaken for proven file corruption`() {
        val path = store.file(media)
        // Opening a directory as a regular stream reliably fails even as root.
        assertTrue(path.mkdir())
        assertThrows(IOException::class.java) { store.verify(media) }
        assertTrue(path.isDirectory)
        assertFalse(store.has(media))
    }

    @Test
    fun `a lasting read error fetches a new copy and keeps the old one until then`() {
        store.file(media).writeBytes(data)
        assertTrue(store.file(media).setReadable(false))
        repeat(2) { assertThrows(IOException::class.java) { store.checkCached(media) } }
        assertFalse(store.checkCached(media))
        assertThrows(IOException::class.java) { store.download(media) { _, _ -> throw IOException("offline") } }
        assertTrue(store.has(media))
        store.download(media, source(data))
        assertTrue(store.checkCached(media))
        assertArrayEquals(data, store.file(media).readBytes())
    }

    @Test
    fun `forgetting content during a download leaves no file behind`() {
        val entered = CountDownLatch(1)
        val resume = CountDownLatch(1)
        val transfer = FutureTask {
            runCatching {
                store.download(media) { _, accept ->
                    entered.countDown()
                    assertTrue(resume.await(5, TimeUnit.SECONDS))
                    accept(0L, ByteArrayInputStream(data))
                }
            }
        }
        Thread(transfer).start()
        assertTrue(entered.await(5, TimeUnit.SECONDS))
        val cleanup = FutureTask { store.retain(emptyList()) }
        Thread(cleanup).start()
        try {
            cleanup.get(1, TimeUnit.SECONDS)
        } finally {
            resume.countDown()
        }
        assertTrue(transfer.get(5, TimeUnit.SECONDS).exceptionOrNull() is IOException)
        assertTrue(dir.list()!!.isEmpty())
    }

    @Test
    fun `playback verification never waits for the next download`() {
        val previous = mediaOf(2, data + 1)
        store.file(previous).writeBytes(data + 1)
        val entered = CountDownLatch(1)
        val resume = CountDownLatch(1)
        val transfer = FutureTask {
            store.download(media) { _, accept ->
                entered.countDown()
                assertTrue(resume.await(5, TimeUnit.SECONDS))
                accept(0L, ByteArrayInputStream(data))
            }
        }
        Thread(transfer).start()
        assertTrue(entered.await(5, TimeUnit.SECONDS))
        val verify = FutureTask { store.verify(previous) }
        Thread(verify).start()
        try {
            assertTrue(verify.get(1, TimeUnit.SECONDS))
            store.retain(listOf(previous, media))
        } finally {
            resume.countDown()
        }
        transfer.get(5, TimeUnit.SECONDS)
        assertTrue(store.has(previous) && store.has(media))
    }

    @Test
    fun `verification deletes damaged files`() {
        store.download(media, source(data))
        assertTrue(store.verify(media))
        store.file(media).writeBytes(data.clone().also { it[1000]++ })
        assertTrue("the size alone does not reveal it", store.has(media))
        assertFalse(store.verify(media))
        assertFalse(store.has(media))
    }

    @Test
    fun `a stalled disk read does not block another clip or delete a replacement`() {
        val small = mediaOf(2, byteArrayOf(123))
        store.download(small, source(byteArrayOf(123)))
        store.file(media).writeBytes(ByteArray(data.size))
        val reading = CountDownLatch(1)
        val resume = CountDownLatch(1)
        val slow = FutureTask {
            store.verify(media) { file ->
                file.inputStream().also {
                    reading.countDown()
                    resume.await(15, TimeUnit.SECONDS)
                }
            }
        }
        Thread(slow).start()
        try {
            assertTrue(reading.await(5, TimeUnit.SECONDS))
            val repair = FutureTask {
                assertTrue(store.verify(small))
                val oldDate = store.file(media).lastModified()
                store.download(media, source(data))
                // Even with the same length and file timestamp the first
                // reader must not use a stale verdict against the new file.
                assertTrue(store.file(media).setLastModified(oldDate))
            }
            Thread(repair).start()
            repair.get(2, TimeUnit.SECONDS)
            assertFalse(slow.isDone)
        } finally {
            resume.countDown()
        }
        assertTrue(slow.get(5, TimeUnit.SECONDS))
        assertTrue(store.verify(media))
    }

    @Test
    fun `cleaning keeps needed files and their partial downloads`() {
        val other = mediaOf(2, data + 1)
        store.download(media, source(data))
        File(dir, other.sha256 + ".part").writeText("x")
        File(dir, "0".repeat(64)).writeText("old")
        store.retain(listOf(media, other))
        assertEquals(setOf(media.sha256, other.sha256 + ".part"), dir.list()!!.toSet())
    }

    @Test
    fun `state survives and damage counts as absent`() {
        val folder = temp.newFolder("state")
        val state = StateStore(folder)
        state.connection = Connection("http://cms:8080", null, "secret")
        state.position = Position(1, 2, 3, 4)
        state.active = Manifest.parse("r1", MANIFEST)
        val again = StateStore(folder)
        assertEquals(Connection("http://cms:8080", null, "secret"), again.connection)
        assertEquals(Position(1, 2, 3, 4), again.position)
        assertEquals("r1", again.active?.revision)
        File(folder, "active.json").writeText("{\"revision\": \"r1\", \"con")
        assertNull(again.active)
        File(folder, "connection.json").writeText("""{"server":"http://cms:90000","token":"stale"}""")
        assertNull(StateStore(folder).connection)
        assertEquals("secret", again.connection?.token)
        File(folder, "connection.json.new").mkdir()
        assertThrows(IOException::class.java) { again.connection = Connection("http://new:8080", null) }
        assertEquals("secret", again.connection?.token)
        again.position = null
        assertNull(again.position)
    }

    @Test
    fun `an incomplete manifest cannot become pending after a restart`() {
        val folder = temp.newFolder("old-player")
        val state = StateStore(folder)
        // Earlier players could persist an update that referenced a missing
        // clip. Recover usable active items but never promote a partial list.
        state.active = Manifest.parse("active", MANIFEST)
        state.pending = Manifest.parse("pending", MANIFEST)
        val restarted = StateStore(folder)
        assertEquals(7L, restarted.active!!.playlists[1]!!.items.single().mediaId)
        assertNull(restarted.pending)
    }

    @Test
    fun `a response with dangling references or duplicate ids cannot displace a working program`() {
        val server = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0)
        val complete = JSONObject(MANIFEST).apply {
            getJSONArray("playlists").getJSONObject(0).getJSONArray("items").remove(1)
        }.toString()
        val cases = listOf(
            MANIFEST,
            JSONObject(complete).put("default_playlist", 4).toString(),
            JSONObject(complete).apply {
                getJSONArray("schedules").getJSONObject(1).put("playlist_id", 9)
            }.toString(),
            JSONObject(complete).apply { getJSONArray("media").apply { put(get(0)) } }.toString(),
            JSONObject(complete).apply { getJSONArray("playlists").apply { put(get(0)) } }.toString(),
        )
        val replies = (cases + complete).iterator()
        server.createContext("/api/device/manifest") { exchange ->
            val response = replies.next().encodeToByteArray()
            exchange.responseHeaders.set("ETag", "\"replacement\"")
            exchange.sendResponseHeaders(200, response.size.toLong())
            exchange.responseBody.use { it.write(response) }
        }
        server.start()
        try {
            val client = CmsClient("http://127.0.0.1:${server.address.port}")
            repeat(cases.size) {
                assertThrows(IOException::class.java) { client.manifest("test", "working", 0) }
            }
            assertEquals("replacement", client.manifest("test", "working", 0)?.revision)
        } finally {
            server.stop(0)
        }
    }

    @Test
    fun `a manifest tolerates unknown schedules but not unsafe names`() {
        val manifest = Manifest.parse("r", MANIFEST)
        assertEquals(1, manifest.schedules.size)
        assertEquals(listOf(7L), manifest.playlists[1]!!.items.map { it.mediaId })
        assertThrows(JSONException::class.java) {
            Manifest.parse("r", MANIFEST.replace("a".repeat(64), "../../../connection.json"))
        }
        assertThrows(JSONException::class.java) {
            Manifest.parse("r", MANIFEST.replace("\"size\": 5", "\"size\": -1"))
        }
    }

    @Test
    fun `typed addresses become base URLs`() {
        val cases = mapOf(
            "signage.local" to "http://signage.local:8080",
            " 192.168.1.5:9000/ " to "http://192.168.1.5:9000",
            "https://CMS.example.com" to "https://cms.example.com",
            "http://host/signox/" to "http://host/signox",
            "[fe80::1]" to "http://[fe80::1]:8080",
            "cms:65536" to null, "cms:0" to null, "https://cms:99999" to null,
            "https://cms/path%20here" to "https://cms/path%20here",
            "ftp://host" to null, "two words" to null, "" to null, "http://" to null,
            "http://user:pw@host" to null, "javascript:alert(1)" to null,
        )
        for ((input, expected) in cases) assertEquals(input, expected, CmsClient.normalize(input))
    }

    private companion object {
        val MANIFEST = """
            {"device": {"id": 1, "name": "TV", "timezone": "Europe/Berlin", "rotation": 45, "volume": 500},
             "default_playlist": 1,
             "playlists": [{"id": 1, "name": "P", "items": [
                 {"media_id": 7, "duration_ms": null, "fit": "cover"}, {"media_id": 8, "duration_ms": 1, "fit": "contain"}]}],
             "schedules": [
                 {"id": 1, "playlist_id": 1, "priority": 1, "rule": {"kind": "lunar", "phase": "full"}},
                 {"id": 2, "playlist_id": 1, "priority": 1, "rule": {"kind": "once", "start": "2026-01-01T10:00", "end": "2026-01-01T11:00"}}],
             "media": [{"id": 7, "name": "a.mp4", "kind": "video", "mime": "video/mp4", "size": 5, "sha256": "${"a".repeat(64)}"}]}
        """.trimIndent()
    }
}
