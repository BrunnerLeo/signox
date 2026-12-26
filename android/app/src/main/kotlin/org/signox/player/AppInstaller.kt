package org.signox.player

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInfo
import android.content.pm.PackageInstaller
import android.os.Build
import java.io.File
import java.io.IOException
import java.security.MessageDigest

/**
 * Replaces this app with a build that the CMS offers. Android accepts only a
 * build that is signed with the key of the installed one.
 */
class AppInstaller(private val context: Context) {
    /** SHA-256 of the installed APK, or null if it cannot be read. */
    val installed: String? by lazy {
        try {
            val digest = MessageDigest.getInstance("SHA-256")
            File(context.applicationInfo.sourceDir).inputStream().use { input ->
                val buffer = ByteArray(128 * 1024)
                while (true) {
                    val n = input.read(buffer)
                    if (n < 0) break
                    digest.update(buffer, 0, n)
                }
            }
            digest.digest().joinToString("") { "%02x".format(it) }
        } catch (_: IOException) {
            null
        }
    }

    /** Hands [file] to the system. The result arrives at [InstallReceiver]. */
    fun install(file: File) {
        val packages = context.packageManager
        val offered = packages.getPackageArchiveInfo(file.path, 0)
            ?: throw IOException("the file is not an Android app")
        val own = packages.getPackageInfo(context.packageName, 0)
        if (offered.packageName != own.packageName) {
            throw IOException("it is the app ${offered.packageName}, but this display runs ${own.packageName}")
        }
        if (offered.code < own.code) {
            throw IOException("version ${offered.versionName} is older than the installed ${own.versionName}")
        }
        val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL)
        params.setAppPackageName(own.packageName)
        params.setSize(file.length())
        // Without a question on the screen, where the system allows that.
        if (Build.VERSION.SDK_INT >= 31) params.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED)
        val installer = packages.packageInstaller
        var id = -1
        try {
            id = installer.createSession(params)
            installer.openSession(id).use { session ->
                session.openWrite("signox.apk", 0, file.length()).use { out ->
                    file.inputStream().use { it.copyTo(out) }
                    session.fsync(out)
                }
                val mutable = if (Build.VERSION.SDK_INT >= 31) PendingIntent.FLAG_MUTABLE else 0
                val result = PendingIntent.getBroadcast(
                    context, id, Intent(context, InstallReceiver::class.java),
                    PendingIntent.FLAG_UPDATE_CURRENT or mutable,
                )
                session.commit(result.intentSender)
            }
        } catch (e: Exception) {
            // Device policy can reject an install with a SecurityException.
            val error = if (e is IOException) e else IOException(e.message ?: e.javaClass.simpleName, e)
            if (id >= 0) {
                try {
                    installer.abandonSession(id)
                } catch (cleanup: RuntimeException) {
                    // Android may already have discarded the session.
                    error.addSuppressed(cleanup)
                }
            }
            throw error
        }
    }

    private val PackageInfo.code: Long
        @Suppress("DEPRECATION")
        get() = if (Build.VERSION.SDK_INT >= 28) longVersionCode else versionCode.toLong()
}

/** Hears from the system how an installation went. */
class InstallReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        when (val status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)) {
            // After success the system ends this app and StartReceiver opens the new one.
            PackageInstaller.STATUS_SUCCESS -> {}
            PackageInstaller.STATUS_PENDING_USER_ACTION -> {
                // The first update, or a system that always asks: someone has to confirm on the screen.
                @Suppress("DEPRECATION")
                val question = intent.getParcelableExtra<Intent>(Intent.EXTRA_INTENT) ?: return
                context.startActivity(question.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            }
            else -> {
                val reason = intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE) ?: "status $status"
                (context.applicationContext as SignoxApp).agent
                    .event("app_update", "Android did not install the app update: $reason")
            }
        }
    }
}
