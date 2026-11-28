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
import app.nectarlink.core.mirrorSoundConfig
import app.nectarlink.services.client.NectarlinkServiceContract

/**
 * The phone's sound while its screen is shared: what apps play (media, games,
 * and apps that don't say), captured via Android 10+
 * [AudioPlaybackCaptureConfiguration] or via the Elevated `shell` helper's
 * internal submix (`"A"` stream) as 48 kHz stereo PCM in 10 ms packets,
 * none while it's silent ([SilenceGate]). With [keepSoundOnPhone], the helper
 * copies playback while the original Android output keeps running (`"A KEEP"`),
 * and Android's own playback capture is the fallback.
 */
class SoundCapture(
    private val projection: MediaProjection?,
    private val stream: MirrorStream,
    private val keepSoundOnPhone: Boolean = false,
    /** Says how the sound was captured in its format (standalone phone sound, for the PC to show). */
    private val reportCaptureMode: Boolean = false,
    private val reportCaptureMode: Boolean = false,
    /** Called once the sound stops (the PC stopped listening, or capture failed). */
    private val onEnded: () -> Unit = {},
) {
    @Volatile private var running = false
    @Volatile private var elevatedSocket: ElevatedAudioStream? = null
    private var thread: Thread? = null

    /**
     * After [start]: whether the sound comes through Android's playback
     * capture, which leaves the phone's speaker playing (the Elevated helper's
     * remote submix takes the sound off it).
     */
    var usesPlaybackCapture = false
        private set

    /** Whether any sound got as far as being sent. */
    @Volatile
    var sentSound = false
        private set

    fun start() {
        if (keepSoundOnPhone && Elevated.canKeepAudioOnPhone()) {
            running = true
            thread = Thread({ runElevated(keepOnPhone = true) }, "sound-capture-elevated").apply {
                priority = Thread.MAX_PRIORITY
                start()
            }
            return
        }

        val record = openPlaybackCapture()
        if (record != null) {
            running = true
            usesPlaybackCapture = true
            thread = Thread({ runRecord(record) }, "sound-capture").apply {
                priority = Thread.MAX_PRIORITY
                start()
            }
            return
        }

        if (!keepSoundOnPhone && Elevated.hasCapability(NectarlinkServiceContract.CAP_DEVICE_AUDIO)) {
            running = true
            thread = Thread({ runElevated(keepOnPhone = false) }, "sound-capture-elevated").apply {
                priority = Thread.MAX_PRIORITY
                start()
            }
            return
        }

        Log.w(TAG, "no sound capture available")
        stream.end()
        onEnded()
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

    private fun runRecord(record: AudioRecord) {
        try {
            captureRecord(record)
        } finally {
            running = false
            stream.end()
            onEnded()
        }
    }

    private fun captureRecord(record: AudioRecord) {
        try {
            record.startRecording()
            sentSound = true
            if (stream.send(VideoPacketKind.CONFIG, 0u, configPacket("media_only")) == MirrorSendResult.CLOSED) return
            val started = SystemClock.elapsedRealtimeNanos()
            val packet = ByteArray(PACKET_BYTES)
            val gate = SilenceGate()
            while (running) {
                var filled = 0
                while (filled < packet.size && running) {
                    val read = record.read(packet, filled, packet.size - filled)
                    if (read < 0) return
                    filled += read
                }
                if (!running) return
                // Nothing goes out while the phone is silent (see SilenceGate).
                if (!gate.shouldSend(packet)) continue
                val time = ((SystemClock.elapsedRealtimeNanos() - started) / 1000).toULong()
                if (stream.send(VideoPacketKind.FRAME, time, packet.copyOf()) == MirrorSendResult.CLOSED) return
            }
        } catch (e: Exception) {
            Log.w(TAG, "sound capture stopped", e)
        } finally {
            runCatching { record.stop() }
            record.release()
        }
    }

    private fun runElevated(keepOnPhone: Boolean) {
        try {
            var attempt = 0
            while (running) {
                val helperEnded = captureElevatedOnce(keepOnPhone)
                if (!retryHelper(attempt, sentSound, helperEnded && running)) break
                // The helper gave nothing: most likely the last session's capture
                // still holds the phone's sound (#1327). One more try, after it lets go.
                Log.i(TAG, "the helper sent no sound; trying once more")
                attempt++
                Thread.sleep(HELPER_RETRY_MS)
            }
            // The copy didn't come: Android's own playback capture still leaves the sound on the phone.
            if (keepOnPhone && running && !sentSound) {
                openPlaybackCapture()?.let {
                    usesPlaybackCapture = true
                    captureRecord(it)
                }
            }
        } catch (_: InterruptedException) {
            // Stopped while waiting to try again.
        } finally {
            running = false
            elevatedSocket = null
            stream.end()
            onEnded()
        }
    }

    /**
     * One capture through the helper. True when the helper ended it (no stream,
     * or its stream closed), false when this side or the PC did.
     */
    private fun captureElevatedOnce(keepOnPhone: Boolean): Boolean {
        val sock = Elevated.openAudioStream(keepOnPhone) ?: return true
        elevatedSocket = sock
        // Stopped while it opened: `stop` couldn't close it yet.
        if (!running) {
            runCatching { sock.close() }
            return false
        }
        try {
            val input = sock.inputStream
            val packet = ByteArray(PACKET_BYTES)
            val gate = SilenceGate()
            var configSent = false
            var started = 0L
            while (running) {
                var filled = 0
                while (filled < packet.size && running) {
                    val read = input.read(packet, filled, packet.size - filled)
                    if (read <= 0) return true
                    filled += read
                }
                if (!running) return false
                if (!configSent) {
                    configSent = true
                    sentSound = true
                    started = SystemClock.elapsedRealtimeNanos()
                    if (stream.send(VideoPacketKind.CONFIG, 0u, configPacket(if (keepOnPhone) "copy" else "device")) == MirrorSendResult.CLOSED) return false
                }
                // Nothing goes out while the phone is silent (see SilenceGate).
                if (!gate.shouldSend(packet)) continue
                val time = ((SystemClock.elapsedRealtimeNanos() - started) / 1000).toULong()
                if (stream.send(VideoPacketKind.FRAME, time, packet.copyOf()) == MirrorSendResult.CLOSED) return false
            }
            return false
        } catch (e: Exception) {
            if (running) Log.w(TAG, "elevated sound capture stopped", e)
            return true
        } finally {
            if (elevatedSocket === sock) elevatedSocket = null
            runCatching { sock.close() }
        }
    }

    private fun configPacket(mode: String): ByteArray =
        if (reportCaptureMode) {
            mirrorSoundConfig(RATE.toUInt(), CHANNELS.toUByte(), mode)
        } else {
            mirrorAudioConfig(RATE.toUInt(), CHANNELS.toUByte())
        }

    fun stop() {
        running = false
        runCatching { elevatedSocket?.close() }
        elevatedSocket = null
        thread = null
    }

    companion object {
        private const val TAG = "SoundCapture"
        private const val RATE = 48_000
        private const val CHANNELS = 2
        /** 10 ms of 16-bit stereo. */
        private const val PACKET_BYTES = RATE / 100 * CHANNELS * 2

        /** How many times the helper is asked before its capture counts as failed. */
        internal const val HELPER_TRIES = 2

        /** The pause before asking the helper again, for its last capture to let go. */
        internal const val HELPER_RETRY_MS = 750L

        /**
         * Whether to ask the helper again after try [attempt] (from 0): only when
         * the helper itself ended it before any sound, and tries are left.
         */
        internal fun retryHelper(attempt: Int, sentSound: Boolean, helperEnded: Boolean): Boolean =
            helperEnded && !sentSound && attempt + 1 < HELPER_TRIES

        /** Whether this phone can share its sound (Elevated helper or Android 10+ with RECORD_AUDIO). */
        fun canCapture(context: Context): Boolean =
            Elevated.hasCapability(NectarlinkServiceContract.CAP_DEVICE_AUDIO) ||
                (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q &&
                    ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED)
    }
}
