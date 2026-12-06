package com.ecosystem.client

import android.content.Context
import android.content.Intent
import android.media.AudioFormat
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.ParcelFileDescriptor
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import java.util.Locale

/**
 * Main-looper Android `SpeechRecognizer` wrapper supporting:
 * 1) Live Phone mic speech-to-text with calibrated dBFS levels & partial transcripts.
 * 2) Android 13+ (API 33+) offline/cloud transcription of streamed 16kHz PCM from the PC's mic.
 */
object TvVoiceRecognizer {
    private val mainHandler = Handler(Looper.getMainLooper())
    private var activeRecognizer: SpeechRecognizer? = null
    private var pcmRecognizer: SpeechRecognizer? = null
    private var currentSessionId: String? = null
    private var lastRmsEmitMs: Long = 0L

    fun startListening(
        context: Context,
        sessionId: String,
        language: String?,
        onEvent: (Map<String, Any?>) -> Unit
    ) {
        val appCtx = context.applicationContext
        mainHandler.post {
            stopInternal()
            if (!SpeechRecognizer.isRecognitionAvailable(appCtx)) {
                onEvent(
                    mapOf(
                        "event" to "error",
                        "sessionId" to sessionId,
                        "message" to "Speech recognition service unavailable on this Phone"
                    )
                )
                return@post
            }

            currentSessionId = sessionId
            val recognizer = SpeechRecognizer.createSpeechRecognizer(appCtx)
            activeRecognizer = recognizer

            recognizer.setRecognitionListener(object : RecognitionListener {
                private var lastPartial = ""

                override fun onReadyForSpeech(params: Bundle?) {
                    onEvent(
                        mapOf(
                            "event" to "ready",
                            "sessionId" to sessionId
                        )
                    )
                }

                override fun onBeginningOfSpeech() {}

                override fun onRmsChanged(rmsdB: Float) {
                    val now = System.currentTimeMillis()
                    if (now - lastRmsEmitMs < 80L) return
                    lastRmsEmitMs = now
                    val dbfs = VoiceSearchPolicy.speechRmsToEstimatedDbfs(rmsdB).toDouble()
                    onEvent(
                        mapOf(
                            "event" to "rms",
                            "sessionId" to sessionId,
                            "rmsDb" to dbfs
                        )
                    )
                }

                override fun onBufferReceived(buffer: ByteArray?) {}

                override fun onEndOfSpeech() {
                    onEvent(mapOf("event" to "end", "sessionId" to sessionId))
                }

                override fun onError(error: Int) {
                    if (activeRecognizer !== recognizer) return
                    activeRecognizer = null
                    recognizer.destroy()
                    if ((error == SpeechRecognizer.ERROR_NO_MATCH || error == SpeechRecognizer.ERROR_SPEECH_TIMEOUT) &&
                        lastPartial.isNotBlank()
                    ) {
                        onEvent(
                            mapOf(
                                "event" to "result",
                                "sessionId" to sessionId,
                                "query" to lastPartial
                            )
                        )
                        return
                    }
                    onEvent(
                        mapOf(
                            "event" to "error",
                            "sessionId" to sessionId,
                            "code" to error,
                            "message" to describeSpeechError(error)
                        )
                    )
                }

                override fun onResults(results: Bundle?) {
                    val list = results?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)
                    val query = list?.firstOrNull()?.trim().orEmpty()
                    if (activeRecognizer === recognizer) {
                        activeRecognizer = null
                        recognizer.destroy()
                    }
                    onEvent(
                        mapOf(
                            "event" to "result",
                            "sessionId" to sessionId,
                            "query" to query
                        )
                    )
                }

                override fun onPartialResults(partialResults: Bundle?) {
                    val list = partialResults?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)
                    val txt = list?.firstOrNull()?.trim().orEmpty()
                    if (txt.isNotEmpty()) {
                        lastPartial = txt
                        onEvent(
                            mapOf(
                                "event" to "partial",
                                "sessionId" to sessionId,
                                "query" to txt
                            )
                        )
                    }
                }

                override fun onEvent(eventType: Int, params: Bundle?) {}
            })

            val intent = buildRecognizerIntent(language)
            try {
                recognizer.startListening(intent)
            } catch (e: Exception) {
                activeRecognizer = null
                try { recognizer.destroy() } catch (_: Exception) {}
                onEvent(
                    mapOf(
                        "event" to "error",
                        "sessionId" to sessionId,
                        "message" to (e.message ?: "Failed to start SpeechRecognizer")
                    )
                )
            }
        }
    }

    fun stopListening() {
        mainHandler.post {
            stopInternal()
        }
    }

    fun transcribePcm(
        context: Context,
        sessionId: String,
        pcmBytes: ByteArray,
        sampleRate: Int,
        language: String?,
        onResult: (query: String?, error: String?) -> Unit
    ) {
        val appCtx = context.applicationContext
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) {
            onResult(null, "PCM audio transcription requires Android 13+")
            return
        }
        mainHandler.post {
            try {
                pcmRecognizer?.destroy()
            } catch (_: Exception) {}
            pcmRecognizer = null

            if (!SpeechRecognizer.isRecognitionAvailable(appCtx)) {
                onResult(null, "Speech recognition service unavailable on this Phone")
                return@post
            }

            val pipe = try {
                ParcelFileDescriptor.createPipe()
            } catch (e: Exception) {
                onResult(null, "Audio pipe failed: ${e.message}")
                return@post
            }
            val readEnd = pipe[0]
            val writeEnd = pipe[1]

            val recognizer = SpeechRecognizer.createSpeechRecognizer(appCtx)
            pcmRecognizer = recognizer
            var settled = false

            recognizer.setRecognitionListener(object : RecognitionListener {
                override fun onReadyForSpeech(params: Bundle?) {}
                override fun onBeginningOfSpeech() {}
                override fun onRmsChanged(rmsdB: Float) {}
                override fun onBufferReceived(buffer: ByteArray?) {}
                override fun onEndOfSpeech() {}
                override fun onPartialResults(partialResults: Bundle?) {}
                override fun onEvent(eventType: Int, params: Bundle?) {}

                override fun onError(error: Int) {
                    if (settled) return
                    settled = true
                    try { readEnd.close() } catch (_: Exception) {}
                    if (pcmRecognizer === recognizer) {
                        pcmRecognizer = null
                    }
                    try { recognizer.destroy() } catch (_: Exception) {}
                    onResult(null, describeSpeechError(error))
                }

                override fun onResults(results: Bundle?) {
                    if (settled) return
                    settled = true
                    try { readEnd.close() } catch (_: Exception) {}
                    val query = results
                        ?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)
                        ?.firstOrNull()
                        ?.trim()
                        .orEmpty()
                    if (pcmRecognizer === recognizer) {
                        pcmRecognizer = null
                    }
                    try { recognizer.destroy() } catch (_: Exception) {}
                    onResult(query, null)
                }
            })

            val intent = buildRecognizerIntent(language).apply {
                putExtra(RecognizerIntent.EXTRA_AUDIO_SOURCE, readEnd)
                putExtra(
                    RecognizerIntent.EXTRA_AUDIO_SOURCE_CHANNEL_COUNT,
                    1
                )
                putExtra(
                    RecognizerIntent.EXTRA_AUDIO_SOURCE_ENCODING,
                    AudioFormat.ENCODING_PCM_16BIT
                )
                putExtra(
                    RecognizerIntent.EXTRA_AUDIO_SOURCE_SAMPLING_RATE,
                    sampleRate.coerceIn(8000, 48000)
                )
            }

            try {
                recognizer.startListening(intent)
                Thread {
                    try {
                        ParcelFileDescriptor.AutoCloseOutputStream(writeEnd).use { out ->
                            out.write(pcmBytes)
                            out.flush()
                        }
                    } catch (_: Exception) {
                        try { writeEnd.close() } catch (_: Exception) {}
                    }
                }.start()
            } catch (e: Exception) {
                settled = true
                try { readEnd.close() } catch (_: Exception) {}
                try { writeEnd.close() } catch (_: Exception) {}
                pcmRecognizer = null
                try { recognizer.destroy() } catch (_: Exception) {}
                onResult(null, e.message ?: "Failed to transcribe PC audio")
            }
        }
    }

    private fun stopInternal() {
        currentSessionId = null
        val rec = activeRecognizer ?: return
        activeRecognizer = null
        try {
            rec.stopListening()
        } catch (_: Exception) {}
        try {
            rec.destroy()
        } catch (_: Exception) {}
    }

    private fun buildRecognizerIntent(language: String?): Intent {
        return Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH).apply {
            putExtra(
                RecognizerIntent.EXTRA_LANGUAGE_MODEL,
                RecognizerIntent.LANGUAGE_MODEL_FREE_FORM
            )
            putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true)
            putExtra(RecognizerIntent.EXTRA_MAX_RESULTS, 1)
            val tag = VoiceSearchPolicy.normalizeSpeechLocale(language)
                ?: Locale.getDefault().toLanguageTag()
            putExtra(RecognizerIntent.EXTRA_LANGUAGE, tag)
        }
    }

    private fun describeSpeechError(code: Int): String = when (code) {
        SpeechRecognizer.ERROR_AUDIO -> "Microphone audio error"
        SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS -> "Microphone permission required on Phone"
        SpeechRecognizer.ERROR_NETWORK, SpeechRecognizer.ERROR_NETWORK_TIMEOUT ->
            "Speech recognition network timeout"
        SpeechRecognizer.ERROR_NO_MATCH -> "Didn't catch any speech"
        SpeechRecognizer.ERROR_RECOGNIZER_BUSY -> "Speech recognizer busy"
        SpeechRecognizer.ERROR_SPEECH_TIMEOUT -> "No speech heard"
        else -> "Speech error ($code)"
    }
}
