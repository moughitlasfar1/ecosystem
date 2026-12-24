package com.ecosystem.client

import android.app.Activity
import android.content.Intent
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.widget.Toast
import org.json.JSONObject
import java.util.UUID

/**
 * Lightweight transparent Android Share Sheet receiver for explicit targets:
 * - `.ShareToPcAlias` ("Send to CachyOS")
 * - `.ShareToTvAlias` ("Send to Smart TV")
 *
 * Text/URL shares dispatch directly over the encrypted background mesh and finish
 * immediately with a single instant toast (no full Flutter UI flash).
 * Image/file shares forward cleanly to MainActivity's encrypted transfer pipeline.
 * Zero plaintext URL/clipboard logging to logcat or disk persistence.
 */
class ShareReceiverActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        handleIncomingShare(intent)
    }

    private fun resolveTarget(intent: Intent): String {
        val cls = intent.component?.className ?: ""
        return when {
            cls.endsWith("ShareToPcAlias") -> "pc"
            cls.endsWith("ShareToTvAlias") -> "tv"
            else -> ""
        }
    }

    private fun handleIncomingShare(incoming: Intent?) {
        if (incoming == null) {
            finish()
            return
        }
        val target = resolveTarget(incoming)
        val hasStream = incoming.action == Intent.ACTION_SEND_MULTIPLE ||
            @Suppress("DEPRECATION") (incoming.getParcelableExtra<android.net.Uri>(Intent.EXTRA_STREAM) != null)

        if (hasStream) {
            forwardToMainActivity(incoming, target)
            return
        }

        val sharedText = incoming.getStringExtra(Intent.EXTRA_TEXT)?.trim()
        if (sharedText.isNullOrEmpty()) {
            finish()
            return
        }
        val subject = incoming.getStringExtra(Intent.EXTRA_SUBJECT)?.trim() ?: ""

        // Ensure background mesh service is alive if possible
        val targetRole = if (target == "tv") "tv" else "pc"
        val destLabel = if (targetRole == "tv") "Smart TV" else "CachyOS"

        val urlMatch = Regex("""https?://[^\s<>"]+""").find(sharedText)
        val isUrl = urlMatch != null && HandoffUrlHelper.isSafeWebUrl(urlMatch.value)
        var posMs: Long? = null
        val payload = JSONObject().apply {
            put("type", "handoff_activity")
            put("device_id", "phone-share")
            put("timestamp", System.currentTimeMillis())
            put("id", UUID.randomUUID().toString())
            put("target", targetRole)
            if (isUrl) {
                val rawUrl = urlMatch!!.value
                posMs = HandoffUrlHelper.extractTimestampMs(rawUrl)
                    ?: queryPhonePositionIfMedia(rawUrl)
                val finalUrl = HandoffUrlHelper.applyTimestamp(rawUrl, posMs)
                put("activity_type", "url")
                put("url", finalUrl)
                put("auto_open", true)
                if (subject.isNotEmpty()) put("title", subject)
                if (posMs != null && posMs!! >= 1000L) put("position_ms", posMs)
            } else {
                put("activity_type", "text")
                put("text", sharedText)
                if (subject.isNotEmpty()) put("title", subject)
            }
        }

        val sent = try {
            EcosystemClipboardService.sendEncryptedMessage(targetRole, payload.toString())
        } catch (_: Exception) {
            false
        }

        if (sent) {
            if (isUrl && posMs != null && posMs!! >= 1000L) {
                try {
                    EcosystemNotificationListener.dispatchMediaTransportAction(this, "pause")
                } catch (_: Exception) {
                }
            }
            val msg = if (isUrl) {
                val at = if (posMs != null && posMs!! >= 1000L) {
                    " at ${HandoffUrlHelper.formatTimestamp(posMs!!)}"
                } else {
                    ""
                }
                if (targetRole == "tv") "Opening on $destLabel$at" else "Sent to $destLabel$at"
            } else {
                "Sent to $destLabel"
            }
            Handler(Looper.getMainLooper()).post {
                Toast.makeText(applicationContext, msg, Toast.LENGTH_SHORT).show()
            }
            finish()
        } else {
            // Peer not connected in background; hand off to MainActivity to reconnect & send
            forwardToMainActivity(incoming, target)
        }
    }

    private fun queryPhonePositionIfMedia(url: String): Long? {
        if (!HandoffUrlHelper.isMediaTimestampHost(url)) return null
        return try {
            val (obj, _) = EcosystemNotificationListener.queryActiveMediaSnapshotJson(this, "phone")
                ?: return null
            val pos = obj.optLong("position_ms", -1L)
            if (pos >= 2000L) pos else null
        } catch (_: Exception) {
            null
        }
    }

    private fun forwardToMainActivity(incoming: Intent, target: String) {
        val fwd = Intent(incoming).apply {
            setClass(this@ShareReceiverActivity, MainActivity::class.java)
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
            if (target.isNotEmpty()) {
                putExtra("ecosystem_share_target", target)
            }
        }
        startActivity(fwd)
        finish()
    }
}
