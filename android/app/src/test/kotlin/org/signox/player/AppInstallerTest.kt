package org.signox.player

import android.app.Application
import android.content.Intent
import android.content.pm.PackageInfo
import android.content.pm.PackageInstaller
import java.io.File
import java.io.IOException
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements
import org.robolectric.shadows.ShadowPackageInstaller

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [28, 34])
class AppInstallerTest {
    private val context: Application = RuntimeEnvironment.getApplication()
    private val installer = AppInstaller(context)
    private val file = File(context.cacheDir, "update.apk").apply { writeText("not parsed in this test") }

    private fun offer(name: String?, code: Int) {
        val info = name?.let { n ->
            PackageInfo().apply {
                packageName = n
                versionName = "0.$code"
                @Suppress("DEPRECATION")
                versionCode = code
            }
        }
        shadowOf(context.packageManager).setPackageArchiveInfo(file.path, info)
    }

    private val own get() = context.packageManager.getPackageInfo(context.packageName, 0)

    @Test
    fun `refuses other apps, older versions and files that are no app`() {
        val sessions = { context.packageManager.packageInstaller.allSessions.size }
        offer(null, 0)
        assertTrue("not an Android app" in assertThrows(IOException::class.java) { installer.install(file) }.message!!)
        offer("org.example.other", 99)
        assertTrue("org.example.other" in assertThrows(IOException::class.java) { installer.install(file) }.message!!)
        @Suppress("DEPRECATION")
        shadowOf(context.packageManager).installPackage(own.apply { versionCode = 5; versionName = "0.5" })
        offer(context.packageName, 4)
        assertEquals(
            "version 0.4 is older than the installed 0.5",
            assertThrows(IOException::class.java) { installer.install(file) }.message,
        )
        assertEquals(0, sessions())
    }

    @Test
    fun `hands a newer build of this app to the system`() {
        offer(context.packageName, 1_000)
        installer.install(file)
        val session = context.packageManager.packageInstaller.allSessions.single()
        assertEquals(context.packageName, session.appPackageName)
    }

    @Implements(PackageInstaller::class)
    class FailingInstaller : ShadowPackageInstaller() {
        var failure: Exception = IOException("Cannot open session")

        @Implementation
        override fun openSession(sessionId: Int): PackageInstaller.Session = throw failure

        @Implementation
        override fun abandonSession(sessionId: Int) {
            super.abandonSession(sessionId)
            throw IllegalStateException("Session already closed")
        }
    }

    @Test
    @Config(shadows = [FailingInstaller::class])
    fun `cleanup failure preserves the original installation error`() {
        offer(context.packageName, 1_000)
        val system = context.packageManager.packageInstaller
        val shadow = shadowOf(system) as FailingInstaller
        for (cause in listOf(IOException("Cannot open session"), SecurityException("Policy denied"))) {
            shadow.failure = cause
            val error = assertThrows(IOException::class.java) { installer.install(file) }
            assertEquals(cause.message, error.message)
            assertTrue(if (cause is IOException) error === cause else error.cause === cause)
            assertEquals(listOf("Session already closed"), error.suppressed.map { it.message })
            assertTrue(system.allSessions.isEmpty())
        }
    }

    @Test
    fun `a refusal of the system reaches the CMS as an event`() {
        val app = context as SignoxApp
        val result = Intent().putExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE_INCOMPATIBLE)
            .putExtra(PackageInstaller.EXTRA_STATUS_MESSAGE, "signatures do not match")
        InstallReceiver().onReceive(context, result)
        assertTrue(app.state.events.any { "signatures do not match" in it.getString("message") })

        // A question of the system is put on the screen.
        val question = Intent("org.signox.test.CONFIRM")
        InstallReceiver().onReceive(
            context,
            Intent().putExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_PENDING_USER_ACTION)
                .putExtra(Intent.EXTRA_INTENT, question),
        )
        assertEquals("org.signox.test.CONFIRM", shadowOf(context).nextStartedActivity.action)
    }
}
