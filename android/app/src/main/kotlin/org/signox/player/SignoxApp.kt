package org.signox.player

import android.annotation.SuppressLint
import android.app.AlarmManager
import android.app.Application
import android.net.ConnectivityManager
import android.net.Network
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.Process
import android.os.StatFs
import android.os.SystemClock
import android.util.Log
import java.io.File
import java.util.concurrent.Executors
import kotlin.system.exitProcess
import org.signox.core.Agent
import org.signox.core.AppUpdates
import org.signox.core.DeviceInfo
import org.signox.core.MediaStore
import org.signox.core.Phase
import org.signox.core.StateStore
import org.signox.core.SyncState

/** Owns everything that outlives the activity. */
class SignoxApp : Application(), Agent.Listener {
    lateinit var state: StateStore
        private set
    lateinit var store: MediaStore
        private set
    lateinit var agent: Agent
        private set

    /** For short disk work that must not delay the screen. */
    val io = Executors.newSingleThreadExecutor()
    private val main = Handler(Looper.getMainLooper())

    /** The visible activity; called on the main thread. */
    var onChange: (() -> Unit)? = null

    val version: String by lazy { packageManager.getPackageInfo(packageName, 0).versionName.orEmpty() }

    override fun onCreate() {
        super.onCreate()
        recovery = CrashRecovery(this)
        installCrashHandler()
        state = StateStore(File(noBackupFilesDir, "state"))
        store = storage("media")
        val model = "${Build.MANUFACTURER} ${Build.MODEL}".trim().take(100)
        val installer = AppInstaller(this)
        agent = Agent(
            state, store, DeviceInfo(model, version, Build.VERSION.RELEASE), this,
            updates = AppUpdates(storage("update"), { installer.installed }, installer::install),
        )
        recovery.recover(agent)
        getSystemService(ConnectivityManager::class.java)
            .registerDefaultNetworkCallback(object : ConnectivityManager.NetworkCallback() {
                override fun onAvailable(network: Network) = agent.wake()
            })
    }

    // Only count space that is currently available to this app. A player
    // must not rely on evicting other apps' caches to complete a download.
    private fun storage(name: String) = MediaStore(File(noBackupFilesDir, name), RESERVE_BYTES) {
        StatFs(noBackupFilesDir.path).availableBytes
    }

    private fun changed() {
        main.post { onChange?.invoke() }
    }

    override fun onPhase(phase: Phase) = changed()

    override fun onContent() = changed()

    override fun onSync(state: SyncState) = changed()

    // ---- Crashes ----------------------------------------------------------

    internal lateinit var recovery: CrashRecovery
        private set

    /** Leaves a note for the next start and asks the system for a restart. */
    // The default handler would cover the screen with a dialog.
    @SuppressLint("DefaultUncaughtExceptionDelegation")
    private fun installCrashHandler() {
        val started = SystemClock.elapsedRealtime()
        Thread.setDefaultUncaughtExceptionHandler { thread, error ->
            try {
                Log.e("Signox", "crash on ${thread.name}", error)
                // A full disk must not prevent the restart alarm.
                try {
                    recovery.record(error)
                } catch (_: Exception) {
                    Log.w("Signox", "Could not save crash information")
                }
                // Slow down if the app crashes again right after starting.
                val delay = if (SystemClock.elapsedRealtime() - started < 60_000) 30_000L else 2_000L
                getSystemService(AlarmManager::class.java).set(
                    AlarmManager.ELAPSED_REALTIME_WAKEUP,
                    SystemClock.elapsedRealtime() + delay,
                    recovery.restart(),
                )
            } finally {
                Process.killProcess(Process.myPid())
                exitProcess(10)
            }
        }
    }

    private companion object {
        const val RESERVE_BYTES = 200L * 1024 * 1024
    }
}
