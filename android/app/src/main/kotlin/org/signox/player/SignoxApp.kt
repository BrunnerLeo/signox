package org.signox.player

import android.annotation.SuppressLint
import android.app.AlarmManager
import android.app.Application
import android.app.PendingIntent
import android.content.Intent
import android.net.ConnectivityManager
import android.net.Network
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.Process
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
        installCrashHandler()
        state = StateStore(File(noBackupFilesDir, "state"))
        store = MediaStore(File(noBackupFilesDir, "media"), RESERVE_BYTES)
        val model = "${Build.MANUFACTURER} ${Build.MODEL}".trim().take(100)
        val installer = AppInstaller(this)
        agent = Agent(
            state, store, DeviceInfo(model, version, Build.VERSION.RELEASE), this,
            updates = AppUpdates(MediaStore(File(noBackupFilesDir, "update"), RESERVE_BYTES), { installer.installed }, installer::install),
        )
        reportLastCrash()
        getSystemService(ConnectivityManager::class.java)
            .registerDefaultNetworkCallback(object : ConnectivityManager.NetworkCallback() {
                override fun onAvailable(network: Network) = agent.wake()
            })
    }

    private fun changed() {
        main.post { onChange?.invoke() }
    }

    override fun onPhase(phase: Phase) = changed()

    override fun onContent() = changed()

    override fun onSync(state: SyncState) = changed()

    // ---- Crashes ----------------------------------------------------------

    private val crashFile by lazy { File(noBackupFilesDir, "crash.txt") }

    /** Leaves a note for the next start and asks the system for a restart. */
    // The default handler would cover the screen with a dialog.
    @SuppressLint("DefaultUncaughtExceptionDelegation")
    private fun installCrashHandler() {
        val started = SystemClock.elapsedRealtime()
        Thread.setDefaultUncaughtExceptionHandler { thread, error ->
            try {
                Log.e("Signox", "crash on ${thread.name}", error)
                val at = error.stackTrace.firstOrNull()?.let { " at ${it.fileName}:${it.lineNumber}" }.orEmpty()
                crashFile.writeText("${System.currentTimeMillis()}\n$error$at")
                // Slow down if the app crashes again right after starting.
                val delay = if (SystemClock.elapsedRealtime() - started < 60_000) 30_000L else 2_000L
                val intent = Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                getSystemService(AlarmManager::class.java).set(
                    AlarmManager.ELAPSED_REALTIME_WAKEUP,
                    SystemClock.elapsedRealtime() + delay,
                    PendingIntent.getActivity(this, 0, intent, PendingIntent.FLAG_IMMUTABLE),
                )
            } finally {
                Process.killProcess(Process.myPid())
                exitProcess(10)
            }
        }
    }

    private fun reportLastCrash() {
        if (!crashFile.exists()) return
        val lines = runCatching { crashFile.readLines() }.getOrDefault(emptyList())
        crashFile.delete()
        val at = lines.firstOrNull()?.toLongOrNull() ?: return
        agent.event("crash", "The app restarted after an error: ${lines.drop(1).joinToString(" ")}", at)
    }

    private companion object {
        const val RESERVE_BYTES = 200L * 1024 * 1024
    }
}
