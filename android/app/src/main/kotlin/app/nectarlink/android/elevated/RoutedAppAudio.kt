// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission: LICENSES/APP-STORE-EXCEPTION.md
package app.nectarlink.android.elevated

import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioRecord
import android.os.Build
import android.os.Process
import android.os.SystemClock
import app.nectarlink.android.BuildConfig
import java.io.IOException
import java.net.Socket
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.locks.ReentrantLock
import kotlin.concurrent.thread

/** One Android playback policy for the default sound and the selected app overrides. */
internal object RoutedAppAudio {
    const val COMMAND_PREFIX = "A ROUTES "
    const val MIN_SDK = Build.VERSION_CODES.TIRAMISU
    private const val MAX_APPS = 8
    private const val RATE = 48_000
    private const val FRAME_BYTES = RATE / 100 * 2 * 2
    private const val QUEUED_FRAMES = 32
    private const val STOP_WAIT_MS = 500L
    private const val CAPTURE_VOICE = "android.permission.CAPTURE_VOICE_COMMUNICATION_OUTPUT"
    private val packageName = Regex("[A-Za-z][A-Za-z0-9_]*(\\.[A-Za-z][A-Za-z0-9_]*)+")
    private val policyLock = ReentrantLock()

    fun validApps(apps: List<String>): Boolean =
        apps.size in 1..MAX_APPS && apps.toSet().size == apps.size &&
            apps.all { it.length <= 255 && packageName.matches(it) }

    fun command(apps: List<String>, keepOnPhone: Boolean): String =
        COMMAND_PREFIX + (if (keepOnPhone) "1 " else "0 ") + apps.joinToString(" ")

    fun acknowledgement(appCount: Int): String = "OK ${(0..appCount).joinToString(" ")}\n"

    fun stream(client: Socket, command: String) {
        if (Build.VERSION.SDK_INT < MIN_SDK || !command.startsWith(COMMAND_PREFIX)) return
        val args = command.removePrefix(COMMAND_PREFIX).split(' ', limit = MAX_APPS + 2)
        val keepOnPhone = when (args.first()) {
            "0" -> false
            "1" -> true
            else -> return
        }
        val apps = args.drop(1)
        if (!validApps(apps)) return
        try {
            // A replacement may arrive just as the older socket's policy is being removed.
            if (!policyLock.tryLock(STOP_WAIT_MS, TimeUnit.MILLISECONDS)) return
            try {
                openPolicy(client, apps, keepOnPhone)
            } finally {
                policyLock.unlock()
            }
        } catch (_: IOException) {
            // The app closed the socket.
        } catch (_: InterruptedException) {
            Thread.currentThread().interrupt()
        } catch (e: Exception) {
            // App names do not belong in the helper's logs.
            System.err.println("can't route phone playback: ${e.javaClass.simpleName}")
        }
    }

    @SuppressLint("MissingPermission", "PrivateApi", "DiscouragedPrivateApi")
    private fun openPolicy(client: Socket, apps: List<String>, keepOnPhone: Boolean) {
        val context = ShellContext.get()
        val audio = checkNotNull(context.getSystemService(AudioManager::class.java))
        val packages = context.packageManager
        val excluded = setOf(packages.getPackageUid(BuildConfig.APPLICATION_ID, 0), Process.myUid())
        val appUids = apps.map { app ->
            val uid = packages.getPackageUid(app, 0)
            check(uid !in excluded && packages.getPackagesForUid(uid)?.singleOrNull() == app) {
                "an app doesn't have its own playback UID"
            }
            uid
        }
        check(appUids.toSet().size == appUids.size) { "apps share a playback UID" }

        val ruleType = Class.forName("android.media.audiopolicy.AudioMixingRule")
        val ruleBuilderType = Class.forName("android.media.audiopolicy.AudioMixingRule\$Builder")
        val mixType = Class.forName("android.media.audiopolicy.AudioMix")
        val mixBuilderType = Class.forName("android.media.audiopolicy.AudioMix\$Builder")
        val policyType = Class.forName("android.media.audiopolicy.AudioPolicy")
        val policyBuilderType = Class.forName("android.media.audiopolicy.AudioPolicy\$Builder")
        val matchUsage = ruleType.getField("RULE_MATCH_ATTRIBUTE_USAGE").getInt(null)
        val matchUid = ruleType.getField("RULE_MATCH_UID").getInt(null)
        val addUsage = ruleBuilderType.getMethod("addRule", AudioAttributes::class.java, Int::class.javaPrimitiveType)
        val include = ruleBuilderType.getMethod("addMixRule", Int::class.javaPrimitiveType, Any::class.java)
        val exclude = ruleBuilderType.getMethod("excludeMixRule", Int::class.javaPrimitiveType, Any::class.java)
        val usages = if (keepOnPhone) {
            // Android refuses even the media mixes if a voice copy is requested without this permission.
            // The stock Android 13 shell doesn't request it. Android 14 and later do.
            val media = intArrayOf(AudioAttributes.USAGE_UNKNOWN, AudioAttributes.USAGE_MEDIA, AudioAttributes.USAGE_GAME)
            if (context.checkSelfPermission(CAPTURE_VOICE) == PackageManager.PERMISSION_GRANTED) {
                media + AudioAttributes.USAGE_VOICE_COMMUNICATION
            } else {
                media
            }
        } else {
            AudioAttributes::class.java.getMethod("getSdkUsages").invoke(null) as IntArray
        }
        val format = AudioFormat.Builder()
            .setSampleRate(RATE)
            .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO)
            .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
            .build()
        val loopback = mixType.getField("ROUTE_FLAG_LOOP_BACK").getInt(null)
        val render = if (keepOnPhone) mixType.getField("ROUTE_FLAG_RENDER").getInt(null) else 0
        val policyBuilder = policyBuilderType.getConstructor(Context::class.java).newInstance(context)
        val mixes = (listOf<Int?>(null) + appUids).map { uid ->
            val builder = ruleBuilderType.getConstructor().newInstance()
            for (usage in usages) {
                addUsage.invoke(builder, AudioAttributes.Builder().setUsage(usage).build(), matchUsage)
            }
            if (uid == null) {
                // This mix covers apps without an override and leaves NectarLink's playback alone.
                for (other in excluded + appUids) exclude.invoke(builder, matchUid, other)
            } else {
                include.invoke(builder, matchUid, uid)
            }
            val rule = ruleBuilderType.getMethod("build").invoke(builder)
            val mixBuilder = mixBuilderType.getConstructor(ruleType).newInstance(rule)
            mixBuilderType.getMethod("setFormat", AudioFormat::class.java).invoke(mixBuilder, format)
            mixBuilderType.getMethod("setRouteFlags", Int::class.javaPrimitiveType).invoke(mixBuilder, loopback or render)
            val mix = mixBuilderType.getMethod("build").invoke(mixBuilder)
            policyBuilderType.getMethod("addMix", mixType).invoke(policyBuilder, mix)
            mix
        }
        val policy = policyBuilderType.getMethod("build").invoke(policyBuilder)
        val register = AudioManager::class.java.getMethod("registerAudioPolicy", policyType)
        val unregister = AudioManager::class.java.getMethod("unregisterAudioPolicy", policyType)
        val createSink = policyType.getMethod("createAudioRecordSink", mixType)
        check(register.invoke(audio, policy) == 0) { "Android refused the device audio policy" }
        val records = mutableListOf<AudioRecord>()
        try {
            for (mix in mixes) {
                val record = createSink.invoke(policy, mix) as? AudioRecord ?: error("no device audio recorder")
                records.add(record)
                check(record.state == AudioRecord.STATE_INITIALIZED) { "audio recorder did not initialize" }
                record.startRecording()
                check(record.recordingState == AudioRecord.RECORDSTATE_RECORDING) { "audio recorder did not start" }
            }
            writeAudio(client, records)
        } finally {
            for (record in records) runCatching { record.release() }
            unregister.invoke(audio, policy)
        }
    }

    private fun writeAudio(client: Socket, records: List<AudioRecord>) {
        client.tcpNoDelay = true
        val output = client.getOutputStream()
        val queue = ArrayBlockingQueue<ByteArray>(QUEUED_FRAMES)
        val active = AtomicBoolean(true)
        fun stop() {
            if (active.getAndSet(false)) runCatching { client.close() }
        }
        val workers = mutableListOf<Thread>()
        try {
            // Acknowledge only once every addressed recorder is running.
            output.write(acknowledgement(records.lastIndex).toByteArray(Charsets.US_ASCII))
            output.flush()
            workers += thread(isDaemon = true, name = "routed-audio-stop") {
                // The app only reads after the command. EOF must stop the inactive mixes too.
                runCatching { client.getInputStream().read() }
                stop()
            }
            for ((slot, record) in records.withIndex()) {
                workers += thread(isDaemon = true, name = "routed-audio-$slot") {
                    val pcm = ByteArray(FRAME_BYTES)
                    try {
                        runCatching { Process.setThreadPriority(Process.THREAD_PRIORITY_AUDIO) }
                        while (active.get() && readFrame(record, pcm)) {
                            // Leave the default stream ticking while no routed app is playing.
                            if (slot == 0 || pcm.any { it != 0.toByte() }) {
                                val tagged = ByteArray(FRAME_BYTES + 1)
                                tagged[0] = slot.toByte()
                                pcm.copyInto(tagged, 1)
                                queue.offer(tagged)
                            }
                        }
                    } catch (e: Exception) {
                        if (active.get()) System.err.println("routed audio recorder stopped: ${e.javaClass.simpleName}")
                    } finally {
                        stop()
                    }
                }
            }
            while (active.get()) {
                val packet = queue.poll(100, TimeUnit.MILLISECONDS) ?: continue
                output.write(packet)
                output.flush()
            }
        } finally {
            stop()
            for (record in records) runCatching { record.stop() }
            val deadline = SystemClock.elapsedRealtime() + STOP_WAIT_MS
            for (worker in workers) {
                val remaining = deadline - SystemClock.elapsedRealtime()
                if (remaining <= 0) break
                worker.join(remaining)
            }
        }
    }

    private fun readFrame(record: AudioRecord, pcm: ByteArray): Boolean {
        var offset = 0
        while (offset < pcm.size) {
            val read = record.read(pcm, offset, pcm.size - offset)
            if (read <= 0) return false
            offset += read
        }
        return true
    }
}
