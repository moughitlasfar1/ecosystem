package com.ecosystem.client

import android.content.Context
import android.graphics.SurfaceTexture
import android.view.Surface
import android.view.TextureView
import android.view.View
import io.flutter.plugin.platform.PlatformView
import io.flutter.plugin.platform.PlatformViewFactory
import io.flutter.plugin.common.StandardMessageCodec

/**
 * Native Android PlatformView exposing a [TextureView] surface directly to the
 * active [ContinuityCameraStreamer] Camera2 capture session so the user sees a
 * live preview without triggering CAMERA_IN_USE conflicts.
 */
class WebcamPreviewViewFactory : PlatformViewFactory(StandardMessageCodec.INSTANCE) {
    override fun create(context: Context, viewId: Int, args: Any?): PlatformView {
        return WebcamPreviewPlatformView(context)
    }
}

private class WebcamPreviewPlatformView(context: Context) : PlatformView {
    private val textureView = TextureView(context)
    private var surface: Surface? = null

    init {
        textureView.surfaceTextureListener = object : TextureView.SurfaceTextureListener {
            override fun onSurfaceTextureAvailable(
                surfaceTexture: SurfaceTexture,
                width: Int,
                height: Int
            ) {
                surfaceTexture.setDefaultBufferSize(width.coerceAtLeast(640), height.coerceAtLeast(480))
                val s = Surface(surfaceTexture)
                surface = s
                EcosystemClipboardService.attachWebcamPreviewSurface(s)
            }

            override fun onSurfaceTextureSizeChanged(
                surfaceTexture: SurfaceTexture,
                width: Int,
                height: Int
            ) {
                // Capture session keeps running cleanly across size changes.
            }

            override fun onSurfaceTextureDestroyed(surfaceTexture: SurfaceTexture): Boolean {
                detachSurface()
                return true
            }

            override fun onSurfaceTextureUpdated(surfaceTexture: SurfaceTexture) = Unit
        }
    }

    private fun detachSurface() {
        val current = surface
        surface = null
        EcosystemClipboardService.attachWebcamPreviewSurface(null)
        try {
            current?.release()
        } catch (_: Exception) {}
    }

    override fun getView(): View = textureView

    override fun dispose() {
        textureView.surfaceTextureListener = null
        detachSurface()
    }
}
