package org.signox.player

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

/**
 * Opens the app after booting or updating. Since Android 10 the system ignores
 * this unless the app may display over other apps; see the menu.
 */
class StartReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != Intent.ACTION_BOOT_COMPLETED && intent.action != Intent.ACTION_MY_PACKAGE_REPLACED) return
        context.startActivity(Intent(context, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    }
}
