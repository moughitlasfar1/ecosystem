package com.ecosystem.client

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.Context
import android.content.Intent
import android.widget.RemoteViews

class EcosystemWidgetProvider : AppWidgetProvider() {
    companion object {
        const val ACTION_VOLUME_UP = "com.ecosystem.client.ACTION_WIDGET_VOLUME_UP"
        const val ACTION_VOLUME_DOWN = "com.ecosystem.client.ACTION_WIDGET_VOLUME_DOWN"
    }

    override fun onReceive(context: Context, intent: Intent) {
        super.onReceive(context, intent)
        when (intent.action) {
            ACTION_VOLUME_UP -> {
                EcosystemClipboardService.sendMediaControl(context, "volume_up")
            }
            ACTION_VOLUME_DOWN -> {
                EcosystemClipboardService.sendMediaControl(context, "volume_down")
            }
        }
    }

    override fun onUpdate(
        context: Context,
        appWidgetManager: AppWidgetManager,
        appWidgetIds: IntArray
    ) {
        for (appWidgetId in appWidgetIds) {
            val views = RemoteViews(context.packageName, R.layout.widget_ecosystem)
            views.setOnClickPendingIntent(
                R.id.widget_btn_touchpad,
                buildActionIntent(context, "touchpad", 8951)
            )
            views.setOnClickPendingIntent(
                R.id.widget_btn_remote,
                buildActionIntent(context, "remote", 8952)
            )
            views.setOnClickPendingIntent(
                R.id.widget_btn_files,
                buildActionIntent(context, "files", 8953)
            )
            views.setOnClickPendingIntent(
                R.id.widget_btn_vol_down,
                buildVolumeBroadcastIntent(context, ACTION_VOLUME_DOWN, 8954)
            )
            views.setOnClickPendingIntent(
                R.id.widget_btn_vol_up,
                buildVolumeBroadcastIntent(context, ACTION_VOLUME_UP, 8955)
            )
            appWidgetManager.updateAppWidget(appWidgetId, views)
        }
    }

    private fun buildVolumeBroadcastIntent(
        context: Context,
        action: String,
        requestCode: Int
    ): PendingIntent {
        val intent = Intent(context, EcosystemWidgetProvider::class.java).apply {
            this.action = action
        }
        return PendingIntent.getBroadcast(
            context,
            requestCode,
            intent,
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        )
    }

    private fun buildActionIntent(
        context: Context,
        action: String,
        requestCode: Int
    ): PendingIntent {
        val intent = Intent(context, MainActivity::class.java).apply {
            this.action = "com.ecosystem.client.WIDGET_ACTION_$action"
            flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP
            putExtra(MainActivity.EXTRA_LAUNCH_ACTION, action)
        }
        return PendingIntent.getActivity(
            context,
            requestCode,
            intent,
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        )
    }
}
