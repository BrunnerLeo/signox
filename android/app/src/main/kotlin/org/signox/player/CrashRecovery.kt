package org.signox.player

import android.app.ActivityManager
import android.app.ActivityOptions
import android.app.ApplicationExitInfo
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.os.Build
import android.util.Log
import java.io.File
import org.signox.core.Agent
import org.signox.core.Media

/**
 * Avoid repeatedly reopening a file that was on screen at a fatal crash.
 * Normal stops, upgrades and low-memory kills do not count as crashes.
 * No disk write is needed on each transition of a short looping playlist.
 */
internal class CrashRecovery(private val context: Context) {
    private val marker = File(context.noBackupFilesDir, "crash.txt")
    private val prefs = context.getSharedPreferences("crashes", Context.MODE_PRIVATE)
    private val recent = mutableMapOf<String, Long>()
    /** Files that were on the screen again at a second crash within the time. */
    private val again = mutableSetOf<String>()
    @Volatile private var current: String? = null

    fun playing(media: Media?) {
        if (media?.sha256 == current) return
        current = media?.sha256
        if (Build.VERSION.SDK_INT >= 30) {
            // Native decoder crashes bypass Thread.UncaughtExceptionHandler.
            // Android can throttle this best-effort diagnostic. Only submit
            // the numeric id, never a path, title, credential or address.
            try {
                context.getSystemService(ActivityManager::class.java)
                    .setProcessStateSummary(media?.id?.toString()?.encodeToByteArray())
            } catch (_: RuntimeException) {
                // Playback must keep running if Android throttles diagnostics.
            }
        }
    }

    fun record(error: Throwable) {
        // Exception messages and causes may contain request or media data.
        val at = error.stackTrace.firstOrNull()?.let { " at ${it.className}.${it.methodName}:${it.lineNumber}" }.orEmpty()
        val detail = (error.javaClass.name + at).take(450)
        Log.e("Signox", "Player crash: $detail")
        marker.writeText("${System.currentTimeMillis()}\nv2\n${current.orEmpty()}\n$detail")
    }

    /** Called once on process start, before playback. Retain several hashes
     * so two bad files cannot make the player alternate between crashes. */
    fun recover(agent: Agent, now: Long = System.currentTimeMillis()) {
        val active = agent.active?.media.orEmpty()
        val valid = active.values.mapTo(HashSet()) { it.sha256 }
        val previous = prefs.all
        previous.forEach { (hash, at) ->
            if (at is Long && hash in valid && now - at in 0 until RETRY_MS) recent[hash] = at
        }
        prefs.getStringSet(AGAIN, null)?.filterTo(again) { it in recent }
        if (marker.exists()) {
            val lines = runCatching { marker.readLines() }.getOrDefault(emptyList())
            marker.delete()
            val at = lines.firstOrNull()?.toLongOrNull() ?: return
            val hash = lines.getOrNull(2)
            if (hash != null && hash in valid && now - at in 0 until RETRY_MS) crashed(hash, at)
            // Older markers contain an unfiltered exception on line two.
            val detail = if (lines.getOrNull(1) == "v2") lines.getOrNull(3) else null
            val message = detail?.let { "The app restarted after $it." } ?: "The app restarted after an error."
            agent.event("crash", message, at)
        } else if (Build.VERSION.SDK_INT >= 30) {
            val exit = runCatching {
                context.getSystemService(ActivityManager::class.java)
                    .getHistoricalProcessExitReasons(null, 0, 1).firstOrNull()
            }.getOrNull()
            if (exit?.reason == ApplicationExitInfo.REASON_CRASH_NATIVE && now - exit.timestamp in 0 until RETRY_MS) {
                val id = exit.processStateSummary?.decodeToString()?.toLongOrNull()
                val hash = id?.let { active[it]?.sha256 }
                if (hash != null && recent[hash] != exit.timestamp) {
                    crashed(hash, exit.timestamp)
                    agent.event("crash", "The app restarted after a native crash while playing media $id.", exit.timestamp)
                }
            }
        }
        if (recent != previous - AGAIN) {
            val save = prefs.edit().clear()
            recent.forEach { (hash, at) -> save.putLong(hash, at) }
            save.putStringSet(AGAIN, again.toSet()).apply()
        }
    }

    private fun crashed(hash: String, at: Long) {
        if (recent.put(hash, at) != null) again += hash
    }

    fun skipped(now: Long): Set<String> {
        recent.entries.removeAll { now - it.value !in 0 until RETRY_MS }
        return recent.keys
    }

    /** The part of [skipped] that stays hidden even if nothing else can play. */
    fun repeated(now: Long): Set<String> = skipped(now) intersect again

    /** Android 15+ requires creator opt-in. The grant belongs exclusively to
     * this immutable one-shot alarm targeting our own activity. Android still
     * decides whether the app has permission to start in the background. */
    fun restart(): PendingIntent {
        val intent = Intent(context, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        val options = if (Build.VERSION.SDK_INT >= 35) {
            val mode = if (Build.VERSION.SDK_INT >= 36) {
                ActivityOptions.MODE_BACKGROUND_ACTIVITY_START_ALLOW_ALWAYS
            } else {
                @Suppress("DEPRECATION")
                ActivityOptions.MODE_BACKGROUND_ACTIVITY_START_ALLOWED
            }
            ActivityOptions.makeBasic().setPendingIntentCreatorBackgroundActivityStartMode(mode).toBundle()
        } else null
        return PendingIntent.getActivity(
            context, 0, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_ONE_SHOT or PendingIntent.FLAG_CANCEL_CURRENT,
            options,
        )
    }

    private companion object {
        const val AGAIN = "again"
        const val RETRY_MS = 10 * 60_000L
    }
}
