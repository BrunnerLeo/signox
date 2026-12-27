package org.signox.player

import android.app.ActivityManager
import android.app.ApplicationExitInfo
import android.content.ComponentName
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.PixelFormat
import android.view.SurfaceView
import android.view.View
import android.view.inputmethod.InputMethodManager
import android.widget.Button
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.TextView
import java.io.File
import java.io.IOException
import java.security.MessageDigest
import java.time.Duration
import java.util.concurrent.CountDownLatch
import java.util.concurrent.FutureTask
import java.util.concurrent.TimeUnit
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.android.controller.ActivityController
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowActivityManager
import org.robolectric.shadows.ShadowAlertDialog
import org.robolectric.shadows.ShadowLog
import org.robolectric.shadows.ShadowStatFs
import org.signox.core.Connection
import org.signox.core.Manifest
import org.signox.core.Position
import org.signox.core.UntrustedCertificateException

/**
 * Runs the real app and activity on the JVM. Video decoding is not available
 * there, so these tests cover everything around it; images are really decoded.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [26, 28, 34, 35, 36])
class MainActivityTest {
    private val app get() = RuntimeEnvironment.getApplication() as SignoxApp
    private lateinit var controller: ActivityController<MainActivity>
    private val activity get() = controller.get()

    private fun launch() {
        controller = Robolectric.buildActivity(MainActivity::class.java).setup()
        idle()
    }

    private fun launchVideo() {
        launch()
        // Android supplies the output size before decoder initialization.
        // Robolectric's holder needs the corresponding platform event.
        val stage = activity.findViewById<FrameLayout>(R.id.stage)
        val output = stage.getChildAt(0) as SurfaceView
        shadowOf(output).fakeSurfaceHolder.emitSurfaceChanged(PixelFormat.RGBA_8888, 1280, 720)
        idle()
    }

    private fun idle() = shadowOf(activity.mainLooper).idle()

    @After
    fun close() {
        if (::controller.isInitialized && !activity.isDestroyed) controller.pause().stop().destroy()
    }

    private fun view(id: Int): View = activity.findViewById(id)
    private fun text(id: Int) = activity.findViewById<TextView>(id).text.toString()
    private fun visible(id: Int) = view(id).isShown
    private fun fixture(name: String) = File(System.getenv("SIGNOX_TESTDATA"), "media/$name")

    /** Puts content in place as a finished synchronisation would. */
    private fun store(vararg names: String, rotation: Int = 0, pin: String? = null) {
        val media = names.distinct().mapIndexed { i, name ->
            val file = fixture(name)
            val hash = MessageDigest.getInstance("SHA-256").digest(file.readBytes()).joinToString("") { "%02x".format(it) }
            file.copyTo(File(app.noBackupFilesDir, "media/$hash"), overwrite = true)
            val (kind, mime) = if (name.endsWith("mp4")) "video" to "video/mp4" else "image" to "image/png"
            """{"id": ${i + 1}, "name": "$name", "kind": "$kind", "mime": "$mime", "size": ${file.length()}, "sha256": "$hash"}"""
        }
        val items = names.map { """{"media_id": ${names.distinct().indexOf(it) + 1}, "duration_ms": 5000, "fit": "contain"}""" }
        app.state.connection = Connection("http://127.0.0.1:9", null, "token")
        app.state.active = Manifest.parse(
            "r1",
            """{"device": {"name": "Lobby", "timezone": "UTC", "rotation": $rotation, "volume": 50, "menu_pin": ${pin?.let { "\"$it\"" }}}, "default_playlist": 1,
                "playlists": [{"id": 1, "name": "P", "items": $items}], "schedules": [], "media": $media}""",
        )
        // The process starts again and finds the stored state.
        app.onCreate()
    }

    private fun await(what: String, condition: () -> Boolean) {
        val end = System.nanoTime() + 15_000_000_000
        while (!condition()) {
            assertTrue("timed out: $what", System.nanoTime() < end)
            Thread.sleep(20)
            // ExoPlayer needs a clock that moves; Robolectric's stands still.
            shadowOf(activity.mainLooper).idleFor(Duration.ofMillis(20))
        }
    }

    @Test
    fun `asks for the server and rejects a bad address`() {
        launch()
        assertTrue(visible(R.id.address) && visible(R.id.connect))
        activity.findViewById<EditText>(R.id.address).setText("not an address")
        view(R.id.connect).performClick()
        assertEquals(activity.getString(R.string.address_invalid), activity.findViewById<EditText>(R.id.address).error.toString())
        activity.findViewById<EditText>(R.id.address).setText("127.0.0.1:9")
        val keyboard = activity.getSystemService(InputMethodManager::class.java)
        keyboard.showSoftInput(view(R.id.address), 0)
        view(R.id.connect).performClick()
        assertFalse("the keyboard would cover the pairing code", shadowOf(keyboard).isSoftInputVisible)
        await("the failed connection is shown") {
            "http://127.0.0.1:9" in (activity.findViewById<EditText>(R.id.address).error?.toString() ?: "")
        }
        assertNull(app.state.connection)
    }

    @Test
    fun `shows stored content without a server`() {
        store("poster.png")
        launch()
        assertFalse(visible(R.id.message))
        await("the image is on the screen") { visible(R.id.image) }
        assertEquals(listOf("poster.png"), app.agent.inUse.map { it.name })
    }

    @Test
    fun `turns the stage for upright screens`() {
        store("poster.png", rotation = 90)
        launch()
        val (root, stage) = view(android.R.id.content) to view(R.id.stage)
        assertEquals(90f, stage.rotation)
        assertNotEquals(root.width, root.height)
        assertEquals(root.height to root.width, stage.layoutParams.width to stage.layoutParams.height)
    }

    @Test
    fun `a crash marker skips the affected file and the rest of the playlist still plays`() {
        store("poster.png", "poster.jpg")
        val hash = app.agent.active!!.media.getValue(1).sha256
        val marker = File(app.noBackupFilesDir, "crash.txt")
        marker.writeText("${System.currentTimeMillis()}\nFailed during image decoding\n$hash")
        app.onCreate()
        launch()
        assertEquals(listOf("poster.jpg"), app.agent.inUse.map { it.name })
        assertFalse(marker.exists())
        assertTrue(app.state.events.any { it.getString("code") == "crash" && hash !in it.getString("message") })
        await("the next image appears") { visible(R.id.image) }
    }

    @Test
    @Config(sdk = [34])
    fun `crash diagnostics omit exception messages from logs disk and events`() {
        store("poster.png")
        val marker = File(app.noBackupFilesDir, "crash.txt")
        val secret = "private-exception-detail"
        app.recovery.record(IllegalStateException("Bearer $secret", IOException(secret)))
        assertFalse(secret in marker.readText())
        val log = ShadowLog.getLogsForTag("Signox").last()
        assertNull(log.throwable)
        assertFalse(secret in log.msg)
        app.recovery.recover(app.agent)
        val event = app.state.events.last().getString("message")
        assertTrue("IllegalStateException" in event)
        assertFalse(secret in event)
    }

    @Test
    @Config(sdk = [34])
    fun `the crash report from an older player cannot forward a private message`() {
        store("poster.png")
        val marker = File(app.noBackupFilesDir, "crash.txt")
        marker.writeText("${System.currentTimeMillis()}\nFailed to connect with private-details\n")
        app.recovery.recover(app.agent)
        assertFalse(marker.exists())
        assertEquals("crash", app.state.events.last().getString("code"))
        assertFalse("private-details" in app.state.events.last().getString("message"))
    }

    @Test
    @Config(sdk = [34])
    fun `a late certificate reply cannot show a dialog on a destroyed activity`() {
        launch()
        val old = activity
        controller.pause().stop().destroy()
        assertTrue(old.isDestroyed)
        old.connectionResult("https://localhost", IOException(UntrustedCertificateException("example", IOException())))
        assertNull(ShadowAlertDialog.getLatestAlertDialog())
    }

    @Test
    @Config(sdk = [34])
    fun `connection status and pairing code are announced to assistive technology`() {
        launch()
        for (id in listOf(R.id.text, R.id.code)) {
            assertEquals(View.ACCESSIBILITY_LIVE_REGION_POLITE, view(id).accessibilityLiveRegion)
        }
    }

    @Test
    @Config(sdk = [34])
    fun `a recorded native decoder crash skips only that media id`() {
        store("poster.png", "poster.jpg")
        val exit = ShadowActivityManager.ApplicationExitInfoBuilder.newBuilder()
            .setPid(123).setProcessName(app.packageName)
            .setReason(ApplicationExitInfo.REASON_CRASH_NATIVE)
            .setTimestamp(System.currentTimeMillis()).setProcessStateSummary("1".encodeToByteArray()).build()
        shadowOf(app.getSystemService(ActivityManager::class.java)).addApplicationExitInfo(exit)
        app.onCreate()
        launch()
        assertEquals(listOf("poster.jpg"), app.agent.inUse.map { it.name })
        assertTrue(app.state.events.any { "native crash" in it.getString("message") })
    }

    @Test
    @Config(sdk = [34])
    fun `a stalled transfer cannot delay recovery from an unplayable clip`() {
        store("red-2s.mp4", "poster.png")
        val storage = app.store
        ShadowStatFs.registerStats(app.noBackupFilesDir, 1_000_000, 900_000, 800_000)
        val started = CountDownLatch(1)
        val resume = CountDownLatch(1)
        val transfer = FutureTask {
            val next = org.signox.core.Media(3, "pending", true, "video/mp4", 1, "b".repeat(64))
            try {
                storage.download(next) { _, _ ->
                    started.countDown()
                    resume.await(30, TimeUnit.SECONDS)
                    throw IOException("network disconnected")
                }
            } catch (_: IOException) {
                // This transfer is intentionally never completed.
            }
        }
        Thread(transfer).start()
        try {
            assertTrue(started.await(5, TimeUnit.SECONDS))
            launchVideo()
            await("the next clip plays before the transfer finishes") {
                visible(R.id.image) && app.agent.inUse.map { it.name } == listOf("poster.png")
            }
            assertFalse(transfer.isDone)
        } finally {
            resume.countDown()
            transfer.get(5, TimeUnit.SECONDS)
            ShadowStatFs.unregisterStats(app.noBackupFilesDir)
        }
    }

    @Test
    fun `crash restarts can only open this player once`() {
        val restart = app.recovery.restart()
        val shadow = shadowOf(restart)
        assertEquals(MainActivity::class.java.name, shadow.savedIntent.component!!.className)
        val flags = android.app.PendingIntent.FLAG_IMMUTABLE or android.app.PendingIntent.FLAG_ONE_SHOT
        assertEquals(flags, shadow.flags and flags)
        if (android.os.Build.VERSION.SDK_INT >= 35) assertTrue(shadow.options != null)
    }

    @Test
    fun `multiple crashed files are temporarily skipped and clean stops are safe`() {
        store("poster.png", "poster.jpg")
        val media = app.agent.active!!.media.values
        for (file in media) {
            app.recovery.playing(file)
            app.recovery.record(IllegalStateException("test"))
            app.onCreate()
        }
        val now = System.currentTimeMillis()
        assertEquals(media.map { it.sha256 }.toSet(), app.recovery.skipped(now))
        assertTrue(app.recovery.skipped(now + 600_000).isEmpty())
        app.recovery.playing(null)
        app.recovery.record(IllegalStateException("after playback stopped"))
        app.recovery.recover(app.agent, now + 600_000)
        assertTrue(app.recovery.skipped(now + 600_000).isEmpty())
    }

    @Test
    fun `one crash does not blank a display with a single clip but a second one does`() {
        store("poster.png")
        val file = app.agent.active!!.media.getValue(1)
        fun crash() {
            app.recovery.playing(file)
            app.recovery.record(IllegalStateException("unrelated"))
            app.onCreate()
        }
        crash()
        launch()
        assertEquals(listOf("poster.png"), app.agent.inUse.map { it.name })
        await("the image stays on the screen") { visible(R.id.image) }
        controller.pause().stop().destroy()
        crash()
        launch()
        assertTrue(app.agent.inUse.isEmpty())
        assertTrue(visible(R.id.message))
        // A restart without another crash must not forget the second one.
        app.onCreate()
        val now = System.currentTimeMillis()
        assertEquals(setOf(file.sha256), app.recovery.repeated(now))
        assertTrue(app.recovery.repeated(now + 600_000).isEmpty())
    }

    @Test
    fun `a stale crash marker does not suppress working files`() {
        store("poster.png")
        val hash = app.agent.active!!.media.getValue(1).sha256
        val marker = File(app.noBackupFilesDir, "crash.txt")
        marker.writeText("${System.currentTimeMillis() - 3_600_000}\nOld failure\n$hash")
        app.onCreate()
        launch()
        assertEquals(listOf("poster.png"), app.agent.inUse.map { it.name })
    }

    @Test
    fun `an unplayable video is skipped and the rest continues`() {
        // Robolectric has no video decoder, which is exactly this situation.
        store("red-2s.mp4", "poster.png")
        launchVideo()
        await("the video is left out") { app.agent.inUse.map { it.name } == listOf("poster.png") }
        await("the image is on the screen") { visible(R.id.image) }
    }

    @Test
    fun `explains when nothing can be played`() {
        store("red-2s.mp4")
        launchVideo()
        await("the message appears") { visible(R.id.message) }
        assertEquals("Lobby", text(R.id.title))
        assertTrue(text(R.id.text).isNotEmpty())
    }

    @Test
    fun `continues at the stored item after a restart`() {
        store("poster.png", "poster.jpg")
        app.state.position = Position(1, 1, 2, 1000)
        launch()
        app.state.position = null
        controller.pause().stop()
        await("the position is stored again") { app.state.position != null }
        assertEquals(1 to 2L, app.state.position!!.let { it.index to it.mediaId })
        controller.start().resume()
    }

    @Test
    fun `the menu offers the home app and can be closed`() {
        store("poster.png")
        launch()
        @Suppress("DEPRECATION")
        if (android.os.Build.VERSION.SDK_INT < 33) activity.onBackPressed()
        else activity.onKeyDown(android.view.KeyEvent.KEYCODE_MENU, android.view.KeyEvent(0, android.view.KeyEvent.KEYCODE_MENU))
        assertTrue(visible(R.id.menu))
        assertTrue("http://127.0.0.1:9" in text(R.id.info))
        activity.findViewById<Button>(R.id.home).performClick()
        val home = ComponentName(app, "org.signox.player.Home")
        assertEquals(PackageManager.COMPONENT_ENABLED_STATE_ENABLED, app.packageManager.getComponentEnabledSetting(home))
        view(R.id.resume).performClick()
        assertFalse(visible(R.id.menu))
    }

    @Test
    fun `the menu opens only with the PIN that the CMS has set`() {
        store("poster.png", pin = "0420")
        launch()
        val pin = activity.findViewById<EditText>(R.id.pin)
        activity.onKeyDown(android.view.KeyEvent.KEYCODE_MENU, android.view.KeyEvent(0, android.view.KeyEvent.KEYCODE_MENU))
        assertTrue(visible(R.id.lock))
        assertFalse(visible(R.id.menu))
        repeat(5) {
            pin.setText("1234")
            view(R.id.unlock).performClick()
            assertEquals("Wrong PIN. Try again.", pin.error.toString())
            assertFalse(visible(R.id.menu))
        }
        // Five wrong attempts block even the right PIN for a minute.
        pin.setText("0420")
        view(R.id.unlock).performClick()
        assertEquals("Too many wrong attempts. Wait a minute.", pin.error.toString())
        assertFalse(visible(R.id.menu))
        org.robolectric.shadows.ShadowSystemClock.advanceBy(Duration.ofSeconds(61))
        view(R.id.unlock).performClick()
        assertTrue(visible(R.id.menu))
        assertFalse(visible(R.id.lock))

        // Every opening asks again, and the question can be left.
        view(R.id.resume).performClick()
        activity.onKeyDown(android.view.KeyEvent.KEYCODE_MENU, android.view.KeyEvent(0, android.view.KeyEvent.KEYCODE_MENU))
        assertTrue(visible(R.id.lock))
        assertEquals("", pin.text.toString())
        view(R.id.lock_back).performClick()
        assertFalse(visible(R.id.lock) || visible(R.id.menu))
    }

    @Test
    fun `a new PIN applies before the files of new content have arrived`() {
        store("poster.png")
        val missing = """{"id": 9, "name": "large.mp4", "kind": "video", "mime": "video/mp4", "size": 2000000000, "sha256": "${"f".repeat(64)}"}"""
        app.state.pending = Manifest.parse(
            "r2",
            """{"device": {"name": "Lobby", "timezone": "UTC", "rotation": 0, "volume": 50, "menu_pin": "0420"}, "default_playlist": 1,
                "playlists": [{"id": 1, "name": "P", "items": [{"media_id": 9, "duration_ms": 5000, "fit": "contain"}]}],
                "schedules": [], "media": [$missing]}""",
        )
        app.onCreate()
        launch()
        activity.onKeyDown(android.view.KeyEvent.KEYCODE_MENU, android.view.KeyEvent(0, android.view.KeyEvent.KEYCODE_MENU))
        assertTrue(visible(R.id.lock))
        assertFalse(visible(R.id.menu))
        activity.findViewById<EditText>(R.id.pin).setText("0420")
        view(R.id.unlock).performClick()
        assertTrue(visible(R.id.menu))
    }

    @Test
    @Config(sdk = [34])
    fun `an incomplete disconnect stays in the menu and can be retried`() {
        store("poster.png")
        launch()
        val blocked = File(app.noBackupFilesDir, "state/connection.json.new")
        assertTrue(blocked.mkdir())
        val entry = File(blocked, "entry").apply { writeText("keep") }
        activity.onKeyDown(android.view.KeyEvent.KEYCODE_MENU, android.view.KeyEvent(0, android.view.KeyEvent.KEYCODE_MENU))
        view(R.id.server).performClick()
        view(R.id.server).performClick()
        await("storage error in the menu") { "storage" in text(R.id.info) }
        assertTrue(visible(R.id.menu))
        assertTrue(app.state.connection != null)
        assertTrue(app.agent.active != null)
        assertTrue(entry.delete() && blocked.delete())
        view(R.id.server).performClick()
        await("back to setup") { visible(R.id.address) }
        assertNull(app.state.connection)
    }

    @Test
    fun `changing the server needs two presses and deletes everything`() {
        store("poster.png")
        launch()
        activity.onKeyDown(android.view.KeyEvent.KEYCODE_MENU, android.view.KeyEvent(0, android.view.KeyEvent.KEYCODE_MENU))
        view(R.id.server).performClick()
        assertTrue(app.state.connection != null)
        view(R.id.server).performClick()
        await("back to setup") { visible(R.id.address) }
        assertNull(app.state.connection)
        assertNull(app.agent.active)
    }

    @Test
    fun `opens after booting`() {
        val app = app
        StartReceiver().onReceive(app, Intent(Intent.ACTION_BOOT_COMPLETED))
        assertEquals(MainActivity::class.java.name, shadowOf(app).nextStartedActivity.component!!.className)
        StartReceiver().onReceive(app, Intent("something.else"))
        assertNull(shadowOf(app).nextStartedActivity)
    }

    @Before
    fun quiet() {
        // Robolectric replaces the process, so the handler must not end it.
        Thread.setDefaultUncaughtExceptionHandler(null)
    }
}
