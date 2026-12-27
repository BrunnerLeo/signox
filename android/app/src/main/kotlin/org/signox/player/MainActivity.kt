package org.signox.player

import android.annotation.SuppressLint
import android.app.Activity
import android.app.AlertDialog
import android.content.ActivityNotFoundException
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.provider.Settings
import android.text.format.Formatter
import android.view.GestureDetector
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.view.WindowManager
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import android.widget.Button
import android.widget.EditText
import android.widget.TextView
import android.widget.Toast
import java.io.IOException
import kotlin.concurrent.thread
import org.signox.core.Clip
import org.signox.core.CmsClient
import org.signox.core.Phase
import org.signox.core.PlaybackState
import org.signox.core.Position
import org.signox.core.Selection
import org.signox.core.explanation
import org.signox.core.select
import org.signox.core.untrustedCertificate

/** The only screen: content, or a message if there is none, and the menu. */
class MainActivity : Activity() {
    private val app get() = application as SignoxApp
    private val handler = Handler(Looper.getMainLooper())
    private var playback: Playback? = null
    private var selection: Selection? = null
    private var playbackPairing = 0L

    /** Failed attempts per file (by hash) since [failuresSince]. */
    private val failures = HashMap<String, Int>()
    private var failuresSince = 0L
    private var revision: String? = null
    private var savedAt = 0L

    private val message by lazy { findViewById<View>(R.id.message) }
    private val title by lazy { findViewById<TextView>(R.id.title) }
    private val text by lazy { findViewById<TextView>(R.id.text) }
    private val code by lazy { findViewById<TextView>(R.id.code) }
    private val address by lazy { findViewById<EditText>(R.id.address) }
    private val connect by lazy { findViewById<Button>(R.id.connect) }
    private val menu by lazy { findViewById<View>(R.id.menu) }
    private val lock by lazy { findViewById<View>(R.id.lock) }
    private val pin by lazy { findViewById<EditText>(R.id.pin) }
    private var wrongPins = 0
    private var pinBlockedUntil = 0L

    // ---- Lifecycle ----------------------------------------------------------

    override fun onCreate(saved: Bundle?) {
        super.onCreate(saved)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        setContentView(R.layout.main)
        findViewById<View>(android.R.id.content).addOnLayoutChangeListener { _, l, t, r, b, ol, ot, or, ob ->
            if (r - l != or - ol || b - t != ob - ot) handler.post { playback?.layoutStage(r - l, b - t) }
        }
        connect.setOnClickListener { connect() }
        address.setOnEditorActionListener { _, action, _ ->
            (action == EditorInfo.IME_ACTION_GO).also { if (it) connect() }
        }
        setUpMenu()
        if (Build.VERSION.SDK_INT >= 33) {
            onBackInvokedDispatcher.registerOnBackInvokedCallback(0) { toggleMenu() }
        }
    }

    override fun onStart() {
        super.onStart()
        playback = Playback(this, findViewById(R.id.stage), findViewById(R.id.image), ::clipStarted, ::clipFailed)
        selection = null
        app.onChange = ::update
        app.agent.start()
        val clock = IntentFilter(Intent.ACTION_TIME_CHANGED).apply { addAction(Intent.ACTION_TIMEZONE_CHANGED) }
        registerReceiver(clockChanged, clock)
        update()
    }

    override fun onStop() {
        super.onStop()
        savePosition()
        unregisterReceiver(clockChanged)
        handler.removeCallbacksAndMessages(null)
        app.onChange = null
        app.agent.playbackChanged(PlaybackState())
        app.agent.inUse = emptyList()
        app.agent.stop()
        playback?.release()
        playback = null
        app.recovery.playing(null)
    }

    override fun onWindowFocusChanged(focused: Boolean) {
        super.onWindowFocusChanged(focused)
        if (focused) hideSystemBars()
    }

    private fun hideSystemBars() {
        if (Build.VERSION.SDK_INT >= 30) {
            @Suppress("DEPRECATION") // Automatic since Android 15, needed before.
            window.setDecorFitsSystemWindows(false)
            window.insetsController?.run {
                hide(WindowInsets.Type.systemBars())
                systemBarsBehavior = WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            }
        } else {
            @Suppress("DEPRECATION")
            window.decorView.systemUiVisibility = View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY or
                View.SYSTEM_UI_FLAG_FULLSCREEN or View.SYSTEM_UI_FLAG_HIDE_NAVIGATION or
                View.SYSTEM_UI_FLAG_LAYOUT_STABLE or View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN or
                View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
        }
    }

    private val clockChanged = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) = update()
    }

    // ---- Content --------------------------------------------------------------

    private val tick = Runnable { update() }

    /** Compares what should be on the screen with what is, and acts on it. */
    private fun update() {
        val playback = playback ?: return
        val now = System.currentTimeMillis()
        val uptime = SystemClock.elapsedRealtime()
        playback.watch(uptime)

        val pairing = app.agent.pairingGeneration
        val manifest = app.agent.active
        if (manifest?.revision != revision || uptime - failuresSince > FORGET_FAILURES_MS) {
            // New content or enough time: give failed files another chance.
            revision = manifest?.revision
            failures.clear()
            failuresSince = uptime
        }
        val failed = failures.filterValues { it >= MAX_FAILURES }.keys
        val next = manifest?.select(now, app.store, failed + app.recovery.skipped(now)).let {
            // One crash proves little about the clip that was on the screen.
            // Trying it again is better than showing nothing.
            if (it?.clips?.isEmpty() == true) manifest?.select(now, app.store, failed + app.recovery.repeated(now)) else it
        }
        if (manifest != null) {
            playback.setRotation(manifest.rotation)
            playback.setVolume(manifest.volume)
        }
        val old = selection
        selection = next
        if (next == null || next.clips.isEmpty()) {
            if (old == null || old.clips.isNotEmpty()) playback.stop()
            playbackPairing = pairing
            app.recovery.playing(null)
            app.agent.inUse = emptyList()
        } else if (old == null || playbackPairing != pairing || old.key != next.key || old.playlistId != next.playlistId) {
            playbackPairing = pairing
            val (index, position) = startOf(next, first = old == null)
            // Files of both lists may be open during the change.
            app.agent.inUse = (old?.clips.orEmpty() + next.clips).map(Clip::media)
            app.recovery.playing(next.clips[index].media)
            playback.play(next.clips, index, position)
        } else {
            app.agent.inUse = next.clips.map(Clip::media)
        }
        report()
        showMessage()
        if (uptime - savedAt > SAVE_MS) savePosition()

        handler.removeCallbacks(tick)
        val wait = ((next?.untilMs ?: Long.MAX_VALUE) - now).coerceIn(0, TICK_MS)
        handler.postDelayed(tick, wait)
    }

    /** Continues at the stored position when the app was restarted. */
    private fun startOf(next: Selection, first: Boolean): Pair<Int, Long> {
        val saved = if (first) app.state.position else null
        val clip = saved?.let { next.clips.getOrNull(it.index) }
        val matches = saved != null && saved.playlistId == next.playlistId && clip?.media?.id == saved.mediaId
        return if (matches) saved.index to saved.positionMs else 0 to 0L
    }

    private fun savePosition() {
        val playlist = selection?.playlistId ?: return
        val playback = playback ?: return
        val clip = playback.current ?: return
        savedAt = SystemClock.elapsedRealtime()
        val position = Position(playlist, playback.index, clip.media.id, playback.positionMs)
        val pairing = playbackPairing
        app.io.execute {
            try {
                app.agent.savePosition(position, pairing)
            } catch (_: IOException) {
                // Only the exact position after a restart is lost.
            }
        }
    }

    private fun report() {
        val s = selection
        val state = when {
            s == null || !s.expected -> "idle"
            s.clips.isEmpty() -> "error"
            playback?.started != true -> "idle"
            else -> "playing"
        }
        val mediaId = if (state == "playing") playback?.current?.media?.id else null
        app.agent.playbackChanged(PlaybackState(state, s?.playlistId, s?.scheduleId, mediaId), playbackPairing)
    }

    private fun clipStarted(clip: Clip) {
        app.recovery.playing(clip.media)
        report()
    }

    private fun clipFailed(clip: Clip, reason: String) {
        val player = playback ?: return
        val pairing = playbackPairing
        val playlist = selection?.playlistId
        val index = player.index
        app.io.execute {
            val intact = app.agent.checkFile(clip.media)
            val message = "${clip.media.name} failed: ${if (intact) reason else "the stored file was damaged"}"
            app.agent.event("playback", message, pairing = pairing)
            handler.post {
                if (playback === player && app.agent.pairingGeneration == pairing) recover(clip, intact, playlist, index)
            }
        }
    }

    /** Retries an intact file once, then leaves it out and goes on. */
    private fun recover(clip: Clip, intact: Boolean, playlist: Long?, index: Int) {
        if (intact) failures.merge(clip.media.sha256, 1, Int::plus)
        update()
        val s = selection ?: return
        // If the list did not change, update() left the failed player alone.
        val unchanged = s.playlistId == playlist && s.clips.getOrNull(index)?.media?.sha256 == clip.media.sha256
        if (s.clips.isEmpty()) return
        if (unchanged) {
            playback?.play(s.clips, index, 0)
        } else if (s.playlistId == playlist) {
            // The failed clip is gone, so the next one moved to its place.
            playback?.play(s.clips, index % s.clips.size, 0)
        }
    }

    // ---- Messages ---------------------------------------------------------------

    private fun showMessage() {
        val playing = selection?.clips?.isNotEmpty() == true
        if (playing) return message.show(false)
        val connection = app.state.connection
        val phase = app.agent.phase
        val setup = connection == null
        val pairing = (phase as? Phase.Pairing)?.takeIf { !setup }

        title.text = when {
            setup -> getString(R.string.setup_title)
            pairing != null -> getString(R.string.pair_title)
            else -> app.agent.active?.deviceName ?: getString(R.string.app_name)
        }
        val sync = app.agent.sync
        text.text = when {
            setup -> getString(R.string.setup_text)
            pairing?.error != null -> getString(R.string.pair_failed, connection.server, pairing.error)
            pairing?.code != null -> getString(R.string.pair_text)
            connection.token == null -> getString(R.string.pair_waiting, connection.server)
            sync.error != null -> getString(R.string.sync_failed, sync.error)
            sync.pendingBytes > 0 -> getString(R.string.downloading, Formatter.formatShortFileSize(this, sync.pendingBytes))
            selection?.expected == true -> getString(R.string.cannot_play)
            else -> getString(R.string.idle)
        }
        code.text = pairing?.code?.let { "${it.take(3)} ${it.drop(3)}" }
        code.show(pairing?.code != null)
        val opening = setup && message.visibility != View.VISIBLE
        address.show(setup)
        connect.show(setup)
        message.show(!menuOpen)
        if (opening) address.requestFocus()
    }

    private fun View.show(visible: Boolean) {
        visibility = if (visible) View.VISIBLE else View.GONE
    }

    // ---- Connecting ---------------------------------------------------------------

    private fun connect() {
        val server = CmsClient.normalize(address.text.toString())
        if (server == null) {
            address.error = getString(R.string.address_invalid)
            return
        }
        connect(server, null)
    }

    private fun connect(server: String, pin: String?) {
        // On TVs it would stay open and cover the pairing code and the content.
        hideKeyboard()
        connect.isEnabled = false
        connect.setText(R.string.connecting)
        thread {
            val error = try {
                CmsClient(server, pin).check()
                app.agent.connect(server, pin)
                null
            } catch (e: IOException) {
                e
            }
            runOnUiThread { connectionResult(server, error) }
        }
    }

    internal fun connectionResult(server: String, error: IOException?) {
        if (isFinishing || isDestroyed) return
        connect.isEnabled = true
        connect.setText(R.string.connect)
        val unknown = error?.untrustedCertificate()
        when {
            error == null -> update()
            unknown != null -> askToTrust(server, unknown.fingerprint)
            else -> address.error = getString(R.string.connect_failed, server, error.explanation())
        }
    }

    private fun askToTrust(server: String, fingerprint: String) {
        AlertDialog.Builder(this)
            .setTitle(R.string.certificate_title)
            .setMessage(getString(R.string.certificate_text, server, fingerprint))
            .setPositiveButton(R.string.trust) { _, _ -> connect(server, fingerprint) }
            .setNegativeButton(R.string.cancel, null)
            .show()
    }

    // ---- Menu -----------------------------------------------------------------------

    private val touch by lazy {
        // A long press, so that a passing touch does not interrupt playback.
        GestureDetector(this, object : GestureDetector.SimpleOnGestureListener() {
            override fun onDown(e: MotionEvent) = true

            override fun onLongPress(e: MotionEvent) = openMenu()
        })
    }

    override fun dispatchTouchEvent(event: MotionEvent): Boolean {
        if (message.visibility != View.VISIBLE && !menuOpen) touch.onTouchEvent(event)
        return super.dispatchTouchEvent(event)
    }

    override fun onKeyDown(key: Int, event: KeyEvent): Boolean {
        if (key == KeyEvent.KEYCODE_MENU) {
            toggleMenu()
            return true
        }
        return super.onKeyDown(key, event)
    }

    @SuppressLint("GestureBackNavigation") // Newer versions use the callback in onCreate.
    @Deprecated("Replaced by OnBackInvokedCallback in Android 13")
    override fun onBackPressed() = toggleMenu()

    /** The menu or the question for its PIN is on the screen. */
    private val menuOpen get() = menu.visibility == View.VISIBLE || lock.visibility == View.VISIBLE

    private fun toggleMenu() = if (menuOpen) closeMenu() else openMenu()

    private val closeLater = Runnable { closeMenu() }

    override fun onUserInteraction() {
        handler.removeCallbacks(closeLater)
        if (menuOpen) handler.postDelayed(closeLater, MENU_MS)
    }

    /** Asks for the PIN first if the CMS has set one. Without a server there is nothing to protect. */
    private fun openMenu() {
        if (app.state.connection == null || app.agent.menuPin == null) return showMenu()
        pin.setText("")
        pin.error = null
        lock.show(true)
        message.show(false)
        pin.requestFocus()
        onUserInteraction()
    }

    private fun checkPin() {
        val now = SystemClock.elapsedRealtime()
        val expected = app.agent.menuPin
        when {
            now < pinBlockedUntil -> pin.error = getString(R.string.pin_wait)
            expected == null || pin.text.toString() == expected -> {
                wrongPins = 0
                hideKeyboard()
                lock.show(false)
                showMenu()
            }
            else -> {
                pin.setText("")
                pin.error = getString(R.string.pin_wrong)
                // Slows down trying all PINs with the remote control.
                if (++wrongPins >= MAX_WRONG_PINS) {
                    wrongPins = 0
                    pinBlockedUntil = now + PIN_BLOCK_MS
                }
            }
        }
    }

    private fun hideKeyboard() =
        getSystemService(InputMethodManager::class.java).hideSoftInputFromWindow(window.decorView.windowToken, 0)

    private fun showMenu() {
        val server = app.state.connection?.server ?: "–"
        findViewById<TextView>(R.id.info).text = getString(R.string.menu_info, server, app.version)
        findViewById<View>(R.id.overlay).show(Build.VERSION.SDK_INT >= 29 && !Settings.canDrawOverlays(this))
        findViewById<Button>(R.id.server).apply {
            show(app.state.connection != null)
            setText(R.string.menu_server)
        }
        showHomeState()
        menu.show(true)
        message.show(false)
        findViewById<View>(R.id.resume).requestFocus()
        onUserInteraction()
    }

    private fun closeMenu() {
        hideKeyboard()
        lock.show(false)
        menu.show(false)
        update()
    }

    private val home by lazy { ComponentName(this, "org.signox.player.Home") }
    private val isHome get() =
        packageManager.getComponentEnabledSetting(home) == PackageManager.COMPONENT_ENABLED_STATE_ENABLED

    private fun showHomeState() =
        findViewById<Button>(R.id.home).setText(if (isHome) R.string.menu_home_off else R.string.menu_home_on)

    private fun setUpMenu() {
        fun on(id: Int, action: (Button) -> Unit) = findViewById<Button>(id).setOnClickListener { action(it as Button) }
        on(R.id.resume) { closeMenu() }
        on(R.id.lock_back) { closeMenu() }
        on(R.id.unlock) { checkPin() }
        pin.setOnEditorActionListener { _, action, _ ->
            (action == EditorInfo.IME_ACTION_DONE).also { if (it) checkPin() }
        }
        on(R.id.overlay) {
            try {
                startActivity(Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION, Uri.fromParts("package", packageName, null)))
                Toast.makeText(this, R.string.menu_overlay_text, Toast.LENGTH_LONG).show()
            } catch (_: ActivityNotFoundException) {
                Toast.makeText(this, R.string.menu_overlay_missing, Toast.LENGTH_LONG).show()
            }
        }
        on(R.id.home) {
            packageManager.setComponentEnabledSetting(
                home,
                if (isHome) PackageManager.COMPONENT_ENABLED_STATE_DISABLED else PackageManager.COMPONENT_ENABLED_STATE_ENABLED,
                PackageManager.DONT_KILL_APP,
            )
            showHomeState()
        }
        on(R.id.server) { button ->
            // The second press confirms.
            if (button.text != getString(R.string.menu_server_confirm)) {
                button.setText(R.string.menu_server_confirm)
            } else {
                button.isEnabled = false
                app.io.execute {
                    val removed = try {
                        app.agent.disconnect()
                        true
                    } catch (_: IOException) {
                        false
                    }
                    runOnUiThread {
                        if (isFinishing || isDestroyed) return@runOnUiThread
                        button.isEnabled = true
                        if (removed) closeMenu()
                        else {
                            findViewById<TextView>(R.id.info).setText(R.string.menu_server_failed)
                            button.requestFocus()
                        }
                    }
                }
            }
        }
        on(R.id.exit) { finish() }
    }

    private companion object {
        const val TICK_MS = 5_000L
        const val SAVE_MS = 30_000L
        const val MENU_MS = 30_000L
        const val MAX_WRONG_PINS = 5
        const val PIN_BLOCK_MS = 60_000L
        const val MAX_FAILURES = 2
        const val FORGET_FAILURES_MS = 10 * 60_000L
    }
}
