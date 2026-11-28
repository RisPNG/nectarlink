// SPDX-License-Identifier: GPL-3.0-or-later
package app.nectarlink.android.mirror

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioPlaybackCaptureConfiguration
import android.media.AudioRecord
import android.media.projection.MediaProjection
import android.os.Build
import android.os.SystemClock
import android.util.Log
import androidx.core.content.ContextCompat
import app.nectarlink.android.elevated.Elevated
import app.nectarlink.android.elevated.ElevatedAudioStream
import app.nectarlink.core.MirrorSendResult
import app.nectarlink.core.MirrorStream
import app.nectarlink.core.VideoPacketKind
import app.nectarlink.core.mirrorAudioConfig
import app.nectarlink.core.mirrorSoundConfig
import app.nectarlink.services.client.NectarlinkServiceContract

/**
 * Phone playback as 48 kHz stereo PCM in 10 ms packets. The Elevated helper
 * can copy playback while leaving the original Android output running.
 * Android's standard [AudioPlaybackCaptureConfiguration] is the fallback
 * for simultaneous playback.
 */
class SoundCapture(
    private val projection: MediaProjection?,
    private val stream: MirrorStream,
    private val keepSoundOnPhone: Boolean = false,
    private val reportCaptureMode: Boolean = false,
    /** Called once the sound stops (the PC stopped listening, or capture failed). */
    private val onEnded: () -> Unit = {},
) {
    @Volatile private var running = false
    @Volatile private var elevatedSocket: ElevatedAudioStream? = null

    /**
     * After [start]: whether the sound comes through Android's playback
     * capture, for the standalone session that mutes the phone.
     */
    var usesPlaybackCapture = false
        private set

    /** Whether any sound got as far as being sent. */
    @Volatile
    var sentSound = false
        private set

    fun start() {
        if (keepSoundOnPhone && Elevated.canKeepAudioOnPhone()) {
            startCapture {
                captureElevated(keepOnPhone = true)
                if (running && !sentSound) openPlaybackCapture()?.let(::capturePlayback)
            }
            return
        }

        val record = openPlaybackCapture()
        if (record != null) {
            usesPlaybackCapture = true
            startCapture { capturePlayback(record) }
            return
        }
        if (!keepSoundOnPhone && Elevated.hasCapability(NectarlinkServiceContract.CAP_DEVICE_AUDIO)) {
            startCapture { captureElevated(keepOnPhone = false) }
            return
        }

        Log.w(TAG, "no sound capture available")
        stream.end()
        onEnded()
    }

    private fun startCapture(capture: () -> Unit) {
        running = true
        Thread({
            try {
                capture()
            } catch (e: Exception) {
                if (running) Log.w(TAG, "sound capture stopped", e)
            } finally {
                running = false
                stream.end()
                onEnded()
            }
        }, "sound-capture").apply {
            priority = Thread.MAX_PRIORITY
            start()
        }
    }

    @SuppressLint("MissingPermission")
    private fun openPlaybackCapture(): AudioRecord? {
        val proj = projection ?: return null
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return null
        val record = runCatching {
            val config = AudioPlaybackCaptureConfiguration.Builder(proj)
                .addMatchingUsage(AudioAttributes.USAGE_MEDIA)
                .addMatchingUsage(AudioAttributes.USAGE_GAME)
                .addMatchingUsage(AudioAttributes.USAGE_UNKNOWN)
                .build()
            val format = AudioFormat.Builder()
                .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                .setSampleRate(RATE)
                .setChannelMask(AudioFormat.CHANNEL_IN_STEREO)
                .build()
            val minimum = AudioRecord.getMinBufferSize(RATE, AudioFormat.CHANNEL_IN_STEREO, AudioFormat.ENCODING_PCM_16BIT)
            AudioRecord.Builder()
                .setAudioFormat(format)
                .setBufferSizeInBytes(maxOf(minimum, PACKET_BYTES * 8))
                .setAudioPlaybackCaptureConfig(config)
                .build()
        }.getOrNull() ?: return null
        if (record.state == AudioRecord.STATE_INITIALIZED) return record
        runCatching { record.release() }
        return null
    }

    private fun capturePlayback(record: AudioRecord) {
        try {
            if (!running) return
            record.startRecording()
            capture(record::read, "media_only")
        } finally {
            runCatching { record.stop() }
            record.release()
        }
    }

    private fun captureElevated(keepOnPhone: Boolean) {
        try {
            Elevated.openAudioStream(keepOnPhone)?.use { socket ->
                elevatedSocket = socket
                try {
                    capture(socket.inputStream::read, if (keepOnPhone) "copy" else "device")
                } finally {
                    elevatedSocket = null
                }
            }
        } catch (e: Exception) {
            if (running) Log.w(TAG, "elevated sound capture stopped", e)
        }
    }

    private fun capture(read: (ByteArray, Int, Int) -> Int, mode: String) {
        val packet = ByteArray(PACKET_BYTES)
        var started = 0L
        while (running) {
            var filled = 0
            while (filled < packet.size && running) {
                val count = read(packet, filled, packet.size - filled)
                if (count <= 0) return
                filled += count
            }
            if (!running) return
            if (!sentSound) {
                sentSound = true
                started = SystemClock.elapsedRealtimeNanos()
                val config = if (reportCaptureMode) {
                    mirrorSoundConfig(RATE.toUInt(), CHANNELS.toUByte(), mode)
                } else {
                    mirrorAudioConfig(RATE.toUInt(), CHANNELS.toUByte())
                }
                if (stream.send(VideoPacketKind.CONFIG, 0u, config) == MirrorSendResult.CLOSED) return
            }
            val time = ((SystemClock.elapsedRealtimeNanos() - started) / 1000).toULong()
            if (stream.send(VideoPacketKind.FRAME, time, packet.copyOf()) == MirrorSendResult.CLOSED) return
        }
    }

    fun stop() {
        running = false
        runCatching { elevatedSocket?.close() }
        elevatedSocket = null
    }

    companion object {
        private const val TAG = "SoundCapture"
        private const val RATE = 48_000
        private const val CHANNELS = 2
        /** 10 ms of 16-bit stereo. */
        private const val PACKET_BYTES = RATE / 100 * CHANNELS * 2

        /** Whether this phone can share its sound (Elevated helper or Android 10+ with RECORD_AUDIO). */
        fun canCapture(context: Context): Boolean =
            Elevated.hasCapability(NectarlinkServiceContract.CAP_DEVICE_AUDIO) ||
                (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q &&
                    ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED)
    }
}
