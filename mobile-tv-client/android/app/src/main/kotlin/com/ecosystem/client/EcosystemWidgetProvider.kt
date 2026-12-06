package com.ecosystem.client

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.Context
import android.content.Intent
import android.widget.RemoteViews

class EcosystemWidgetProvider : AppWidgetProvider() {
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
            appWidgetManager.updateAppWidget(appWidgetId, views)
        }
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
