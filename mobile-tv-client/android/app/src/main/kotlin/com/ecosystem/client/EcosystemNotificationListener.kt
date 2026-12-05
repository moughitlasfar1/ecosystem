package com.ecosystem.client

import android.app.Notification
import android.app.RemoteInput
import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.service.notification.NotificationListenerService
import android.service.notification.StatusBarNotification
import org.json.JSONObject
import java.util.concurrent.ConcurrentHashMap

/**
 * Captures posted and dismissed Android notifications, parses inline `RemoteInput`
 * quick-reply actions, and relays them over `EcosystemClipboardService`'s encrypted link.
 *
 * Also executes incoming `notification_action` (`reply` / `dismiss`) requests from PC.
 */
class EcosystemNotificationListener : NotificationListenerService() {
    companion object {
        private const val PREFS = "ecosystem_notif_filter"
        private const val KEY_ALLOWED = "allowed_packages"
        private const val KEY_DENIED = "denied_packages"

        private val DEFAULT_BLOCKED_KEYWORDS = listOf(
            "bank", "wallet", "pay", "paypal", "revolut", "wise", "monzo", "chase", "wellsfargo",
            "authenticator", "authy", "1password", "bitwarden", "keepass", "lastpass"
        )

        @Volatile
        private var instance: EcosystemNotificationListener? = null

        private val replyActions = ConcurrentHashMap<String, Pair<Notification.Action, RemoteInput>>()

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

        fun performRemoteReply(context: Context, notificationId: String, replyText: String): Boolean {
            val pair = replyActions[notificationId] ?: return false
            val (action, remoteInput) = pair
            val pendingIntent = action.actionIntent ?: return false
            return try {
                val fillIntent = Intent()
                val bundle = Bundle().apply {
                    putCharSequence(remoteInput.resultKey, replyText)
                }
                RemoteInput.addResultsToIntent(arrayOf(remoteInput), fillIntent, bundle)
                pendingIntent.send(context, 0, fillIntent)
                true
            } catch (_: Exception) {
                false
            }
        }

        fun dismissNotification(notificationId: String): Boolean {
            replyActions.remove(notificationId)
            val svc = instance ?: return false
            return try {
                svc.cancelNotification(notificationId)
                true
            } catch (_: Exception) {
                false
            }
        }
    }

    override fun onListenerConnected() {
        super.onListenerConnected()
        instance = this
    }

    override fun onListenerDisconnected() {
        if (instance === this) instance = null
        super.onListenerDisconnected()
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

        // Inspect actions for inline RemoteInput (Quick Reply)
        var canReply = false
        var replyLabel: String? = null
        val actions = sbn.notification.actions
        if (actions != null) {
            for (action in actions) {
                val inputs = action.remoteInputs
                if (inputs != null && inputs.isNotEmpty() && action.actionIntent != null) {
                    if (replyActions.size > 100) {
                        replyActions.clear()
                    }
                    replyActions[sbn.key] = Pair(action, inputs[0])
                    canReply = true
                    replyLabel = action.title?.toString()?.takeIf { it.isNotBlank() } ?: "Reply"
                    break
                }
            }
        }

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
            .put("can_reply", canReply)
        if (replyLabel != null) {
            json.put("reply_label", replyLabel)
        }

        EcosystemClipboardService.sendRawJson(json.toString())
    }

    override fun onNotificationRemoved(sbn: StatusBarNotification?) {
        if (sbn == null || sbn.packageName == packageName) return
        replyActions.remove(sbn.key)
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
