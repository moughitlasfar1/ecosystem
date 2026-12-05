package com.ecosystem.client

import android.app.Notification
import android.content.Context
import android.service.notification.NotificationListenerService
import android.service.notification.StatusBarNotification
import org.json.JSONObject

/**
 * Captures posted and dismissed Android notifications and relays them directly over
 * `EcosystemClipboardService`'s persistent background WebSocket.
 *
 * Privacy filter (M4): banking, authenticator, and private messaging apps are blocked
 * by default unless explicitly opted-in by the user.
 */
class EcosystemNotificationListener : NotificationListenerService() {
    companion object {
        private const val PREFS = "ecosystem_notif_filter"
        private const val KEY_ALLOWED = "allowed_packages"
        private const val KEY_DENIED = "denied_packages"

        private val DEFAULT_BLOCKED_KEYWORDS = listOf(
            "bank", "wallet", "pay", "paypal", "revolut", "wise", "monzo", "chase", "wellsfargo",
            "authenticator", "authy", "1password", "bitwarden", "keepass", "lastpass",
            "whatsapp", "telegram", "signal", "messenger", "messaging", "mms", "sms", "viber"
        )

        fun isPackageAllowed(context: Context, pkg: String): Boolean {
            val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            val allowed = prefs.getStringSet(KEY_ALLOWED, emptySet()) ?: emptySet()
            if (pkg in allowed) return true
            val denied = prefs.getStringSet(KEY_DENIED, emptySet()) ?: emptySet()
            if (pkg in denied) return false
            val lower = pkg.lowercase()
            return DEFAULT_BLOCKED_KEYWORDS.none { lower.contains(it) }
        }

        fun setPackageAllowed(context: Context, pkg: String, allow: Boolean) {
            val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            val allowed = (prefs.getStringSet(KEY_ALLOWED, emptySet()) ?: emptySet()).toMutableSet()
            val denied = (prefs.getStringSet(KEY_DENIED, emptySet()) ?: emptySet()).toMutableSet()
            if (allow) {
                allowed.add(pkg)
                denied.remove(pkg)
            } else {
                denied.add(pkg)
                allowed.remove(pkg)
            }
            prefs.edit()
                .putStringSet(KEY_ALLOWED, allowed)
                .putStringSet(KEY_DENIED, denied)
                .apply()
        }
    }

    override fun onNotificationPosted(sbn: StatusBarNotification?) {
        if (sbn == null) return
        if (sbn.packageName == packageName) return
        if (sbn.isOngoing) return
        if (!isPackageAllowed(this, sbn.packageName)) return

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
        if (!isPackageAllowed(this, sbn.packageName)) return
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
