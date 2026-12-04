package com.ecosystem.client

import android.app.Notification
import android.service.notification.NotificationListenerService
import android.service.notification.StatusBarNotification
import org.json.JSONObject

/**
 * Captures posted and dismissed Android notifications and relays them directly over
 * `EcosystemClipboardService`'s persistent background WebSocket so notification mirroring
 * continues 24/7 even when the Flutter UI is closed.
 */
class EcosystemNotificationListener : NotificationListenerService() {

    override fun onNotificationPosted(sbn: StatusBarNotification?) {
        if (sbn == null) return
        if (sbn.packageName == packageName) return
        if (sbn.isOngoing) return

        val extras = sbn.notification.extras
        val title = extras.getCharSequence(Notification.EXTRA_TITLE)?.toString()?.trim() ?: ""
        val body = extras.getCharSequence(Notification.EXTRA_TEXT)?.toString()?.trim()
            ?: extras.getCharSequence(Notification.EXTRA_BIG_TEXT)?.toString()?.trim()
            ?: ""

        if (title.isEmpty() && body.isEmpty()) return

        val appName = resolveAppLabel(sbn.packageName)
        val json = JSONObject()
            .put("type", "notification_mirror")
            .put("device_id", EcosystemClipboardService.currentDeviceId(this))
            .put("timestamp", System.currentTimeMillis())
            .put("notification_id", sbn.key)
            .put("package_name", sbn.packageName)
            .put("app_name", appName)
            .put("title", title)
            .put("body", body)
            .put("category", sbn.notification.category ?: "msg")
            .put("dismissed", false)
            .toString()

        EcosystemClipboardService.sendRawJson(json)
    }

    override fun onNotificationRemoved(sbn: StatusBarNotification?) {
        if (sbn == null || sbn.packageName == packageName) return
        val json = JSONObject()
            .put("type", "notification_mirror")
            .put("device_id", EcosystemClipboardService.currentDeviceId(this))
            .put("timestamp", System.currentTimeMillis())
            .put("notification_id", sbn.key)
            .put("package_name", sbn.packageName)
            .put("app_name", resolveAppLabel(sbn.packageName))
            .put("title", "")
            .put("body", "")
            .put("category", sbn.notification.category ?: "msg")
            .put("dismissed", true)
            .toString()

        EcosystemClipboardService.sendRawJson(json)
    }

    private fun resolveAppLabel(pkg: String): String {
        return try {
            val appInfo = packageManager.getApplicationInfo(pkg, 0)
            packageManager.getApplicationLabel(appInfo).toString()
        } catch (_: Exception) {
            pkg
        }
    }
}
