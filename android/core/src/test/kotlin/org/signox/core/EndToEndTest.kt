package org.signox.core

import java.io.ByteArrayOutputStream
import java.io.File
import java.time.Instant
import java.time.LocalDateTime
import java.time.ZoneOffset
import java.time.temporal.ChronoUnit
import java.util.concurrent.CountDownLatch
import java.util.concurrent.FutureTask
import java.util.concurrent.TimeUnit
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.assertThrows
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

/** The player core against the real CMS binary, over real connections. */
abstract class EndToEnd {
    @get:Rule
    val temp = TemporaryFolder()
    lateinit var cms: Cms
    private val open = mutableListOf<AutoCloseable>()

    protected fun <T : AutoCloseable> T.closing() = also { open += it }

    @Before
    fun startCms() {
        cms = Cms(temp.newFolder("cms")).closing().apply { start() }
    }

    @After
    fun closeAll() = open.asReversed().forEach(AutoCloseable::close)

    protected val playerDir: File by lazy { temp.newFolder("player") }
    protected fun player(free: () -> Long = { Long.MAX_VALUE }) = HeadlessPlayer(playerDir, free).closing()

    /** A ZIP with deterministic bytes. The cut-connection test needs a
     * payload that remains large after DEFLATE. */
    protected fun appZip(build: Int, bytes: Int = 100): ByteArray {
        val output = ByteArrayOutputStream()
        ZipOutputStream(output).use { zip ->
            for (name in listOf("AndroidManifest.xml", "classes.dex")) {
                zip.putNextEntry(ZipEntry(name).apply { time = 1700000000000L })
                zip.write(kotlin.random.Random(build).nextBytes(if (name == "classes.dex") bytes else 40))
                zip.closeEntry()
            }
        }
        return output.toByteArray()
    }

    /** Random content behind a valid MP4 header, for larger downloads. */
    protected fun bigVideo(name: String, bytes: Int): File {
        val file = File(temp.root, name)
        val padding = ByteArray(bytes).also { java.util.Random(bytes.toLong()).nextBytes(it) }
        file.writeBytes(fixture("red-2s.mp4").readBytes())
        val size = bytes + 8
        file.appendBytes(byteArrayOf((size shr 24).toByte(), (size shr 16).toByte(), (size shr 8).toByte(), size.toByte()))
        file.appendBytes("free".encodeToByteArray() + padding)
        return file
    }
}

class AcceptanceTest : EndToEnd() {
    /** The acceptance scenario, apart from the picture on the screen. */
    @Test
    fun `upload, pair, assign, schedule, go offline and return`() {
        val red = cms.upload(fixture("red-2s.mp4"))
        val blue = cms.upload(fixture("blue-3s.mp4"))
        val loop = cms.playlist("Loop", red, blue)
        val player = player()
        val id = player.pairWith(cms)
        assertEquals(emptyList<String>(), player.playing())

        cms.default(loop)
        await("the playlist arrives") { player.playing() == listOf("red-2s.mp4", "blue-3s.mp4") }

        val now = Instant.now().truncatedTo(ChronoUnit.MINUTES)
        fun local(minutes: Long) = LocalDateTime.ofInstant(now.plusSeconds(minutes * 60), ZoneOffset.UTC).toString().take(16)
        val special = cms.playlist("Special", blue)
        cms.scheduleOnce(special, local(60), local(120))
        await("the schedule arrives") { player.agent.active?.schedules?.size == 1 }
        await("the CMS sees the display up to date") { cms.device(id).getBoolean("in_sync") }

        cms.kill()
        await("the player notices") { player.errors.isNotEmpty() }
        val inSchedule = now.toEpochMilli() + 90 * 60_000
        assertEquals("offline: default", listOf("red-2s.mp4", "blue-3s.mp4"), player.playing())
        assertEquals("offline: scheduled", listOf("blue-3s.mp4"), player.playing(inSchedule))
        assertEquals("offline: afterwards", 2, player.playing(now.toEpochMilli() + 121 * 60_000).size)

        // The device restarts while the CMS is still away.
        player.close()
        val restarted = player()
        assertEquals(listOf("red-2s.mp4", "blue-3s.mp4"), restarted.playing())
        restarted.agent.start()

        cms.start()
        val green = cms.upload(fixture("green-2s.mp4"))
        cms.change(loop, "Loop", green)
        await("the update arrives after the outage") { restarted.playing() == listOf("green-2s.mp4") }
        await("recovered") { restarted.agent.sync == SyncState() }
        assertEquals(listOf("blue-3s.mp4"), restarted.playing(inSchedule))
        await("unused files are deleted") {
            restarted.agent.wake()
            !restarted.store.file(restarted.media(red)).exists()
        }
    }

    // `red` is no longer in the manifest, so build its key from the fixture.
    private fun HeadlessPlayer.media(id: Long) = fixture("red-2s.mp4").let {
        val hash = java.security.MessageDigest.getInstance("SHA-256").digest(it.readBytes())
        Media(id, it.name, true, "video/mp4", it.length(), hash.joinToString("") { b -> "%02x".format(b) })
    }
}

class InterruptionTest : EndToEnd() {
    @Test
    fun `a pairing confirmed during an outage survives a player restart`() {
        val link = Network(cms.port).closing()
        val first = player()
        first.agent.connect(link.url, null)
        first.agent.start()
        await("code") { (first.agent.phase as? Phase.Pairing)?.code != null }
        val code = (first.agent.phase as Phase.Pairing).code!!
        link.connected = false
        await("a failed pairing poll") { (first.agent.phase as? Phase.Pairing)?.error != null }
        assertEquals(code, (first.agent.phase as Phase.Pairing).code)
        cms.pair(code)
        first.close()
        val restarted = player()
        link.connected = true
        restarted.agent.start()
        await("resume pairing", 5) { restarted.agent.active != null }
        assertEquals(Phase.Ready, restarted.agent.phase)
    }

    @Test
    fun `a new playlist cannot activate with a damaged cached file of the right size`() {
        val red = cms.upload(fixture("red-2s.mp4"))
        val blue = cms.upload(fixture("blue-3s.mp4"))
        val loop = cms.playlist("Loop", red)
        cms.default(loop)
        val first = player()
        first.pairWith(cms)
        val original = first.agent.active!!.media.getValue(red)
        val file = first.store.file(original)
        first.close()
        file.writeBytes(ByteArray(original.size.toInt()))
        cms.change(loop, "Loop", blue, red)
        val second = player()
        second.agent.start()
        await("the changed playlist") { second.playing().size == 2 }
        assertArrayEquals(fixture("red-2s.mp4").readBytes(), file.readBytes())
    }

    @Test
    fun `old content plays until the new download is complete and verified`() {
        val network = Network(cms.port).closing()
        val red = cms.upload(fixture("red-2s.mp4"))
        val loop = cms.playlist("Loop", red)
        cms.default(loop)
        val player = player()
        player.pairWith(cms, network.url)
        await("first content") { player.playing() == listOf("red-2s.mp4") }

        // Every connection now breaks long before the file is complete.
        val file = bigVideo("big.mp4", 900_000)
        network.cutAfter = 200_000
        val big = cms.upload(file)
        network.delivered = 0
        cms.change(loop, "Loop", big)
        val seen = mutableSetOf<List<String>>()
        await("the download completes in pieces") {
            seen += player.playing()
            "big.mp4" in player.playing()
        }
        assertEquals(setOf(listOf("red-2s.mp4"), listOf("big.mp4")), seen)
        assertTrue("connections were cut", player.errors.isNotEmpty())
        assertTrue("resumed instead of restarted: ${network.delivered}", network.delivered < 1_300_000)
        assertTrue(player.store.verify(player.agent.active!!.media.getValue(big)))
    }

    @Test
    fun `a crash during a download resumes from the partial file`() {
        val network = Network(cms.port).closing()
        val player = player()
        player.pairWith(cms, network.url)
        network.cutAfter = 300_000
        val big = cms.upload(bigVideo("big.mp4", 900_000))
        cms.default(cms.playlist("Loop", big))
        val part = { File(playerDir, "media").listFiles().orEmpty().firstOrNull { it.name.endsWith(".part") } }
        await("a partial file") { (part()?.length() ?: 0) > 100_000 }
        player.close()
        Thread.sleep(300)
        val before = part()!!.length()
        network.cutAfter = Long.MAX_VALUE
        network.delivered = 0
        val restarted = player()
        assertEquals("nothing unfinished is played", emptyList<String>(), restarted.playing())
        restarted.agent.start()
        await("complete") { restarted.playing() == listOf("big.mp4") }
        assertTrue("$before bytes were reused", network.delivered < 900_000 + 100_000 - before)
    }

    @Test
    fun `network loss and return without a CMS restart`() {
        val network = Network(cms.port).closing()
        val red = cms.upload(fixture("red-2s.mp4"))
        val loop = cms.playlist("Loop", red)
        cms.default(loop)
        val player = player()
        player.pairWith(cms, network.url)
        await("content") { player.playing().isNotEmpty() }
        network.connected = false
        await("noticed") { player.agent.sync.error != null }
        cms.change(loop, "Loop", red, red)
        assertEquals(1, player.playing().size)
        network.connected = true
        await("caught up") { player.playing().size == 2 }
        await("no error left") { player.agent.sync.error == null }
    }

    @Test
    fun `damaged files are replaced`() {
        val red = cms.upload(fixture("red-2s.mp4"))
        cms.default(cms.playlist("Loop", red))
        val player = player()
        player.pairWith(cms)
        await("content") { player.playing().isNotEmpty() }
        val media = player.agent.active!!.media.getValue(red)
        val file = player.store.file(media)
        file.writeBytes(ByteArray(file.length().toInt()))
        assertFalse(player.agent.checkFile(media))
        assertEquals(emptyList<String>(), player.playing())
        await("downloaded again", 40) { player.playing().isNotEmpty() }
        assertTrue(player.store.verify(media))
        assertTrue("an intact file is not the problem", player.agent.checkFile(media))
    }
}

class LimitsTest : EndToEnd() {
    @Test
    fun `a failed credential removal leaves the old program available for retry`() {
        cms.default(cms.playlist("Loop", cms.upload(fixture("red-2s.mp4"))))
        val player = player()
        player.pairWith(cms)
        await("content") { player.playing().isNotEmpty() }
        player.agent.stop()
        val old = player.state.connection
        val blocked = File(playerDir, "state/connection.json.new")
        assertTrue(blocked.mkdir())
        val entry = File(blocked, "unrelated").apply { writeText("keep") }
        assertThrows(java.io.IOException::class.java) { player.agent.disconnect() }
        assertEquals(old, player.state.connection)
        assertEquals(old, StateStore(File(playerDir, "state")).connection)
        assertEquals(listOf("red-2s.mp4"), player.playing())
        assertEquals("keep", entry.readText())
        assertTrue(entry.delete() && blocked.delete())
        blocked.writeText("interrupted credential write")
        player.agent.disconnect()
        assertFalse(blocked.exists())
        assertNull(player.state.connection)
        assertTrue(player.playing().isEmpty())
    }

    @Test
    fun `a restart after credential removal finishes an interrupted disconnect`() {
        cms.default(cms.playlist("Loop", cms.upload(fixture("red-2s.mp4"))))
        val player = player()
        player.pairWith(cms)
        await("content") { player.playing().isNotEmpty() }
        player.agent.stop()
        player.agent.event("playback", "previous display")
        player.state.connection = null
        val restarted = player()
        assertNull(restarted.agent.active)
        assertNull(restarted.state.active)
        assertEquals(0L, restarted.store.usedBytes())
        assertTrue(restarted.state.events.isEmpty())
    }

    @Test
    fun `damaged credentials hide the previous program without destroying its cache`() {
        cms.default(cms.playlist("Loop", cms.upload(fixture("red-2s.mp4"))))
        val player = player()
        player.pairWith(cms)
        await("content") { player.playing().isNotEmpty() }
        player.agent.stop()
        val credential = File(playerDir, "state/connection.json")
        val saved = credential.readBytes()
        credential.writeText("interrupted")
        val blocked = player()
        assertNull(blocked.agent.active)
        assertTrue(blocked.store.usedBytes() > 0)
        credential.writeBytes(saved)
        assertEquals(listOf("red-2s.mp4"), player().playing())
    }

    @Test
    fun `a different server never inherits the previous sync error or progress`() {
        val network = Network(cms.port).closing()
        val player = player()
        player.pairWith(cms, network.url)
        network.connected = false
        await("a failed request") { player.agent.sync.error != null }
        player.agent.disconnect()
        assertEquals(SyncState(), player.agent.sync)
        val second = Cms(temp.newFolder("second")).closing().apply { start() }
        val id = player.pairWith(second)
        await("a report on the new server") { second.device(id).optJSONObject("status") != null }
        assertTrue(second.device(id).getJSONObject("status").isNull("sync_error"))
    }

    @Test
    fun `a failed connection write can be retried without restarting the player`() {
        val player = player()
        player.agent.start()
        val blocked = File(playerDir, "state/connection.json.new")
        assertTrue(blocked.mkdir())
        assertThrows(java.io.IOException::class.java) { player.agent.connect(cms.url, null) }
        assertTrue(blocked.delete())
        player.agent.connect(cms.url, null)
        await("pairing after a storage failure", 5) { (player.agent.phase as? Phase.Pairing)?.code != null }
    }

    @Test
    fun `a failed server change preserves the current offline program and events`() {
        val network = Network(cms.port).closing()
        cms.default(cms.playlist("Loop", cms.upload(fixture("red-2s.mp4"))))
        val player = player()
        player.pairWith(cms, network.url)
        await("content") { player.playing().isNotEmpty() }
        val connection = player.state.connection
        network.connected = false
        player.agent.stop()
        player.agent.event("playback", "preserve this event")
        val blocked = File(playerDir, "state/connection.json.new")
        assertTrue(blocked.mkdir())
        assertThrows(java.io.IOException::class.java) { player.agent.connect(cms.url, null) }
        assertTrue(blocked.delete())
        assertEquals(connection, player.state.connection)
        assertEquals(listOf("red-2s.mp4"), player.playing())
        val restarted = player()
        assertEquals(connection, restarted.state.connection)
        assertEquals(listOf("red-2s.mp4"), restarted.playing())
        assertTrue(restarted.state.events.any { it.getString("message") == "preserve this event" })
    }

    @Test
    fun `a crash during a server change cannot expose the old program to a new pairing`() {
        cms.default(cms.playlist("Loop", cms.upload(fixture("red-2s.mp4"))))
        val player = player()
        player.pairWith(cms)
        await("content") { player.playing().isNotEmpty() }
        player.agent.stop()
        player.agent.event("playback", "from previous pairing")
        // The new connection reached disk but process death interrupted cleanup.
        player.state.connection = Connection("https://new.example.test")
        val restarted = player()
        assertNull(restarted.agent.active)
        assertNull(restarted.state.active)
        assertEquals(0L, restarted.store.usedBytes())
        assertTrue(restarted.state.events.isEmpty())
    }

    @Test
    fun `a player upgrade keeps the paired playlist playable before the CMS is reachable`() {
        val network = Network(cms.port).closing()
        val names = listOf("red-2s.mp4", "blue-3s.mp4")
        val ids = names.map { cms.upload(fixture(it)) }
        cms.default(cms.playlist("Both", *ids.toLongArray()))
        val old = player()
        old.pairWith(cms, network.url)
        await("both files cached") { old.playing() == names }
        val token = old.state.connection!!.token!!
        val sha = cms.offerApp(appZip(2))
        await("installer handover") { old.installs.isNotEmpty() }
        network.connected = false
        old.close()
        val upgraded = player().apply { installedApp = sha }
        assertEquals(token, upgraded.state.connection!!.token)
        assertEquals(names, upgraded.playing())
        upgraded.agent.start()
        await("offline after upgrade") { upgraded.agent.sync.error != null }
        assertNull(upgraded.state.triedApp)
        assertTrue(File(playerDir, "update").listFiles()!!.isEmpty())
        assertEquals(names, upgraded.playing())
        network.connected = true
        upgraded.agent.wake()
        await("new build reported") {
            JSONObject(cms.call("GET", "/api/player-app")).getInt("installed") == 1
        }
        assertTrue(upgraded.installs.isEmpty())
    }

    @Test
    fun `without space the old content stays and the CMS shows why`() {
        var free = Long.MAX_VALUE
        val red = cms.upload(fixture("red-2s.mp4"))
        val loop = cms.playlist("Loop", red)
        cms.default(loop)
        val player = player { free }
        val id = player.pairWith(cms)
        await("content") { player.playing().isNotEmpty() }
        free = 100_000
        cms.change(loop, "Loop", cms.upload(bigVideo("big.mp4", 900_000)))
        await("the CMS shows the reason") {
            "Not enough storage" in cms.device(id).optJSONObject("status")?.optString("sync_error").orEmpty()
        }
        assertEquals(listOf("red-2s.mp4"), player.playing())
        assertFalse(cms.device(id).getBoolean("in_sync"))
        free = Long.MAX_VALUE
        await("continues once there is space") { player.playing() == listOf("big.mp4") }
    }

    @Test
    fun `an unreadable cached file does not hold up new content`() {
        val red = cms.upload(fixture("red-2s.mp4"))
        val loop = cms.playlist("Loop", red)
        cms.default(loop)
        val first = player()
        first.pairWith(cms)
        await("content") { first.playing().isNotEmpty() }
        val cached = first.store.file(first.agent.active!!.media.values.single())
        first.close()
        // The next process has not verified this file yet.
        assertTrue(cached.setReadable(false))
        cms.change(loop, "Loop", red, cms.upload(fixture("poster.png")))
        val second = player()
        second.agent.start()
        await("the new playlist") { second.playing() == listOf("red-2s.mp4", "poster.png") }
        assertArrayEquals(fixture("red-2s.mp4").readBytes(), cached.readBytes())
    }

    @Test
    fun `a late verification cannot send the previous display's playback event`() {
        cms.default(cms.playlist("Loop", cms.upload(fixture("red-2s.mp4"))))
        val player = player()
        val id = player.pairWith(cms)
        await("content") { player.playing().isNotEmpty() }
        val file = player.agent.active!!.media.values.single()
        val pairing = player.agent.pairingGeneration
        val reading = CountDownLatch(1)
        val finish = CountDownLatch(1)
        val check = FutureTask {
            val intact = player.store.verify(file) { path ->
                path.inputStream().also {
                    reading.countDown()
                    assertTrue(finish.await(15, TimeUnit.SECONDS))
                }
            }
            player.agent.event("playback", "previous display: ${file.name}", pairing = pairing)
            player.agent.savePosition(Position(1, 0, file.id, 500L), pairing)
            intact
        }
        Thread(check).start()
        try {
            assertTrue(reading.await(5, TimeUnit.SECONDS))
            cms.call("DELETE", "/api/devices/$id/credential")
            await("the next pairing") { (player.agent.phase as? Phase.Pairing)?.code != null }
        } finally {
            finish.countDown()
        }
        assertFalse(check.get(5, TimeUnit.SECONDS))
        assertTrue(player.state.events.isEmpty())
        assertNull(player.state.position)
    }

    @Test
    fun `revocation stops playback even when storage cannot record the change yet`() {
        val network = Network(cms.port).closing()
        cms.default(cms.playlist("Loop", cms.upload(fixture("red-2s.mp4"))))
        val player = player()
        val id = player.pairWith(cms, network.url)
        await("content") { player.playing().isNotEmpty() }
        val blocked = File(playerDir, "state/connection.json.new")
        assertTrue(blocked.mkdir())
        cms.call("DELETE", "/api/devices/$id/credential")
        await("revocation with a storage warning", 5) { (player.agent.phase as? Phase.Pairing)?.error != null }
        assertNull(player.agent.active)
        assertEquals(0L, player.store.usedBytes())
        network.connected = false
        player.agent.stop()
        player.agent.start()
        assertTrue(blocked.delete())
        await("the credential is forgotten even offline", 5) {
            player.state.connection?.let { it.token == null && it.server == network.url } == true
        }
        assertNull(StateStore(File(playerDir, "state")).connection!!.token)
        network.connected = true
        player.agent.wake()
        await("new pairing without restarting", 5) { (player.agent.phase as? Phase.Pairing)?.code != null }
    }

    @Test
    fun `revoking a display deletes its content and asks for a new pairing`() {
        cms.default(cms.playlist("Loop", cms.upload(fixture("red-2s.mp4"))))
        val player = player()
        val id = player.pairWith(cms)
        await("content") { player.playing().isNotEmpty() }
        val old = player.state.connection!!.token
        player.agent.inUse = player.agent.active!!.media.values
        val leftover = File(playerDir, "update/old.part").also { it.writeText("interrupted") }
        cms.call("DELETE", "/api/devices/$id/credential")
        await("a new code") { (player.agent.phase as? Phase.Pairing)?.code != null }
        assertNull(player.agent.active)
        assertEquals(0L, player.store.usedBytes())
        assertFalse(leftover.exists())
        cms.pair((player.agent.phase as Phase.Pairing).code!!)
        await("content again") { player.playing().isNotEmpty() }
        assertNotEquals(old, player.state.connection!!.token)
    }

    @Test
    fun `the app that the CMS offers is fetched, verified and handed over once`() {
        val network = Network(cms.port).closing()
        val player = player()
        val id = player.pairWith(cms, network.url)
        val app = { JSONObject(cms.call("GET", "/api/player-app")) }
        val apk = appZip(1, 400_000)

        // The connection breaks in the middle; the download continues.
        network.cutAfter = 150_000
        val sha = cms.offerApp(apk)
        await("the app is handed over") { player.installs.size == 1 }
        assertArrayEquals(apk, player.installs[0])
        assertEquals(0, app().getInt("installed"))

        // Android replaces the running process when installing the APK.
        player.close()
        network.cutAfter = Long.MAX_VALUE
        val upgraded = player().apply { installedApp = sha }
        upgraded.agent.start()
        await("the CMS knows the build") { app().getInt("installed") == 1 }
        await("the file is deleted before a long poll ends", 5) { File(playerDir, "update").listFiles()!!.isEmpty() }

        // A build that Android refuses is reported and not tried again.
        var attempts = 0
        upgraded.install = {
            attempts++
            throw java.io.IOException("it is older than the installed version")
        }
        cms.offerApp(appZip(2))
        await("the reason reaches the CMS") { "it is older than the installed version" in cms.call("GET", "/api/devices/$id/events") }
        cms.default(cms.playlist("Loop", cms.upload(fixture("red-2s.mp4"))))
        await("content still arrives") { upgraded.playing() == listOf("red-2s.mp4") }
        assertEquals(1, attempts)
        assertEquals(1, player.installs.size)
        assertTrue(upgraded.installs.isEmpty())
    }

    @Test
    fun `new content does not wait for an app update`() {
        val network = Network(cms.port).closing()
        val player = player()
        player.pairWith(cms, network.url)
        val playingAtInstall = java.util.concurrent.CopyOnWriteArrayList<List<String>>()
        player.install = { playingAtInstall.add(player.playing()) }
        // Both arrive in one answer of the CMS.
        network.connected = false
        cms.default(cms.playlist("Loop", cms.upload(fixture("red-2s.mp4"))))
        cms.offerApp(appZip(1))
        network.connected = true
        await("the app is handed over") { playingAtInstall.isNotEmpty() }
        assertEquals(listOf(listOf("red-2s.mp4")), playingAtInstall)
    }

    @Test
    fun `a system that forbids installations does not stop the player, also after a restart`() {
        val player = player()
        val id = player.pairWith(cms)
        var attempts = 0
        player.install = {
            attempts++
            throw SecurityException("installations are not allowed on this device")
        }
        val apk = appZip(1)
        cms.offerApp(apk)
        await("the reason reaches the CMS") { "installations are not allowed" in cms.call("GET", "/api/devices/$id/events") }
        val red = cms.upload(fixture("red-2s.mp4"))
        val loop = cms.playlist("Loop", red)
        cms.default(loop)
        await("content still arrives") { player.playing() == listOf("red-2s.mp4") }
        assertEquals(1, attempts)

        // The same build is not tried again when the app starts anew.
        player.close()
        val restarted = player()
        restarted.install = { attempts++ }
        restarted.agent.start()
        cms.change(loop, "Loop", red, red)
        await("the restarted player synchronises") { restarted.playing().size == 2 }
        assertEquals(1, attempts)
        // Another build, or the same one offered anew, gets its own attempt.
        cms.offerApp(appZip(2))
        await("the other build is handed over") { attempts == 2 }
        cms.call("DELETE", "/api/player-app")
        cms.change(loop, "Loop", red)
        await("the offer is gone") { restarted.playing().size == 1 }
        cms.offerApp(appZip(2))
        await("the build that is offered again is handed over") { attempts == 3 }
    }

    @Test
    fun `events and playback reach the CMS`() {
        val red = cms.upload(fixture("red-2s.mp4"))
        val loop = cms.playlist("Loop", red)
        cms.default(loop)
        val player = player()
        val id = player.pairWith(cms)
        player.agent.playbackChanged(PlaybackState("playing", loop, null, red))
        player.agent.event("playback", "Test message")
        await("status") { cms.device(id).optJSONObject("status")?.optString("playback") == "playing" }
        await("event") { "Test message" in cms.call("GET", "/api/devices/$id/events") }
        Thread.sleep(1500)
        assertEquals("sent once", 1, Regex("Test message").findAll(cms.call("GET", "/api/devices/$id/events")).count())
    }

    @Test
    fun `a player upgrade redacts old queued crash text before reconnecting`() {
        val old = player()
        val id = old.pairWith(cms)
        cms.kill()
        old.agent.event("crash", "The app restarted after an error: private-details")
        old.agent.event("playback", "Another event")
        old.close()
        val current = player()
        assertTrue(current.state.events.none { "private-details" in it.getString("message") })
        cms.start()
        current.agent.start()
        val history = { cms.call("GET", "/api/devices/$id/events") }
        await("both queued events") { "Another event" in history() && "crash" in history() }
        assertFalse("private-details" in history())
    }

    @Test
    fun `events survive restarts while the CMS is away`() {
        val first = player()
        val id = first.pairWith(cms)
        cms.kill()
        first.agent.event("crash", "Offline message")
        first.close()
        player().close()

        cms.start()
        player().agent.start()
        val events = { Regex("Offline message").findAll(cms.call("GET", "/api/devices/$id/events")).count() }
        await("the event arrives") { events() == 1 }
        await("sent events are forgotten") { player().state.events.isEmpty() }
    }
}

class TlsTest {
    @get:Rule
    val temp = TemporaryFolder()

    @Test
    fun `TLS connections reuse a context only for the current pin`() {
        fun sockets(pin: String?): javax.net.ssl.SSLSocketFactory {
            val c = java.net.URI("https://localhost/").toURL().openConnection() as javax.net.ssl.HttpsURLConnection
            CertificatePin.forPin(pin).applyTo(c)
            return c.sslSocketFactory
        }
        val first = sockets("a")
        assertTrue(first === sockets("a"))
        assertFalse(first === sockets("b"))
        assertFalse(first === sockets(null))
        assertFalse(first === sockets("a"))
    }

    @Test
    fun `a self-signed certificate works only after its fingerprint is confirmed`() {
        val (cert, key) = temp.root.let { File(it, "cert.pem") to File(it, "key.pem") }
        val openssl = ProcessBuilder(
            "openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1", "-nodes", "-days", "2",
            "-subj", "/CN=signox-test", "-keyout", key.path, "-out", cert.path,
        ).redirectErrorStream(true).start()
        val output = openssl.inputStream.readBytes().decodeToString()
        assertEquals(output, 0, openssl.waitFor())
        Cms(temp.newFolder("cms"), cert to key).use { cms ->
            cms.start()
            val error = runCatching { CmsClient(cms.url).check() }.exceptionOrNull()!!
            val fingerprint = error.untrustedCertificate()!!.fingerprint
            assertEquals(95, fingerprint.length)
            try {
                for ((year, reason) in listOf("2015" to "not valid yet", "2050" to "expired")) {
                    CertificatePin.clock = { java.util.Date.from(Instant.parse("$year-01-01T00:00:00Z")) }
                    val wrongDate = runCatching { CmsClient(cms.url, fingerprint).check() }.exceptionOrNull()!!
                    assertTrue(wrongDate.explanation(), reason in wrongDate.explanation() && "date and time" in wrongDate.explanation())
                }
            } finally {
                CertificatePin.clock = { java.util.Date() }
            }
            CmsClient(cms.url, fingerprint).check()
            val other = fingerprint.replaceRange(0, 2, if (fingerprint.startsWith("00")) "11" else "00")
            assertTrue(runCatching { CmsClient(cms.url, other).check() }.exceptionOrNull()!!.untrustedCertificate() != null)
        }
    }
}
