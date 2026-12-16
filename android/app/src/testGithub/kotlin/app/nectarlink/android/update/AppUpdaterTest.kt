// SPDX-License-Identifier: GPL-3.0-or-later
package app.nectarlink.android.update

import app.nectarlink.android.ui.StoreLinks
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.IOException

class AppUpdaterTest {
    @Test
    fun versionsCompare() {
        assertTrue(AppUpdater.isNewer("0.1.0", "0.0.1"))
        assertTrue(AppUpdater.isNewer("1.0", "0.9.9"))
        assertTrue(AppUpdater.isNewer("0.2.0", "0.2.0-beta.1"))
        assertTrue(AppUpdater.isNewer("0.2.0-beta.2", "0.2.0-beta.1"))
        assertFalse(AppUpdater.isNewer("0.0.1", "0.0.1"))
        assertFalse(AppUpdater.isNewer("0.0.1", "0.1.0"))
        assertFalse(AppUpdater.isNewer("garbage", "0.1.0"))
        assertFalse(AppUpdater.isNewer("0.1.0-", "0.0.1"))
    }

    @Test
    fun nightliesSortByNumberBetweenReleases() {
        // Numbers, not text: 10 comes after 9.
        assertTrue(AppUpdater.isNewer("0.1.5-nightly.10", "0.1.5-nightly.9"))
        assertFalse(AppUpdater.isNewer("0.1.5-nightly.9", "0.1.5-nightly.10"))
        assertTrue(AppUpdater.isNewer("0.1.5-nightly.1", "0.1.4"))
        assertTrue(AppUpdater.isNewer("0.1.5", "0.1.5-nightly.42"))
        assertFalse(AppUpdater.isNewer("0.1.5-nightly.42", "0.1.5"))
        assertEquals(0, AppUpdater.compareVersions("0.1.5+abc", "0.1.5+def"))
        assertEquals(42, AppUpdater.nightlyBuild("0.1.5-nightly.42"))
        assertNull(AppUpdater.nightlyBuild("0.1.5"))
        assertNull(AppUpdater.nightlyBuild("0.2.0-beta.1"))
    }

    private fun feed(channel: String, version: String, files: String): JSONObject = JSONObject(
        """{"schema":1,"channel":"$channel","version":"$version","name":"Amber Clover",
            "notes":"${StoreLinks.RELEASES}/tag/v${version.substringBefore('+')}","files":[$files]}""",
    )

    private fun apk(version: String, url: String = "${StoreLinks.RELEASES}/download/v$version/Nectarlink-$version-android.apk") =
        """{"name":"Nectarlink-$version-android.apk","url":"$url","sha256":"${"A".repeat(64)}","size":1}"""

    @Test
    fun aGoodFeedGivesAnUpdateWithItsHashAndName() {
        val checked = AppUpdater.checkedFeed(feed("nightly", "0.1.5-nightly.7", apk("0.1.5-nightly.7")), AppUpdater.Channel.Nightly, singleFeed = false)
        val update = AppUpdater.feedUpdate(checked, "0.1.5-nightly.6")!!
        assertEquals("0.1.5-nightly.7", update.version)
        assertEquals("a".repeat(64), update.sha256)
        assertEquals("Amber Clover", update.name)
        // Not newer: nothing to install.
        assertNull(AppUpdater.feedUpdate(checked, "0.1.5-nightly.7"))
    }

    @Test
    fun buildNumbersBreakTiesOnlyForDistributionReleases() {
        assertTrue(AppUpdater.isNewer("0.1.7+build.1", "0.1.7"))
        assertTrue(AppUpdater.isNewer("0.1.7+build.10", "0.1.7+build.9"))
        assertFalse(AppUpdater.isNewer("0.1.7+build.9", "0.1.7+build.10"))
        assertFalse(AppUpdater.isNewer("0.1.7+build.10", "0.1.7+build.10"))
        assertFalse(AppUpdater.isNewer("0.1.7+build.10", "0.1.8"))
        assertFalse(AppUpdater.isNewer("0.1.7+build.bad", "0.1.6"))
        assertEquals(0, AppUpdater.compareVersions("0.1.7+canary.5", "0.1.7"))
    }

    private fun distributionApk(): JSONObject {
        val tag = "v0.1.7-canary.1234abcd"
        val url = "${StoreLinks.RELEASES}/download/$tag/Nectarlink-0.1.7-android.apk"
        return JSONObject(apk("0.1.7", url)).put("version", "0.1.7+build.4").put("notes", "${StoreLinks.RELEASES}/tag/$tag")
    }

    @Test
    fun distributionChecksTheApkVersionAndNotesEvenWhenAnotherPlatformIsNewer() {
        val apk = distributionApk()
        val windows = JSONObject(apk("0.1.8").replace("android.apk", "x64-setup.exe"))
            .put("version", "0.1.8+build.6").put("notes", "${StoreLinks.RELEASES}/tag/v0.1.8")
        val feed = feed("stable", "0.1.8+build.6", "$windows,$apk")
        val checked = AppUpdater.checkedFeed(feed, AppUpdater.Channel.Stable, singleFeed = true)
        val update = AppUpdater.feedUpdate(checked, "0.1.7+build.3")!!
        assertEquals("0.1.7+build.4", update.version)
        assertEquals(apk.getString("notes"), update.notesUrl)
        assertEquals(apk.getString("url"), update.apkUrl)
        assertEquals("a".repeat(64), update.sha256)
        assertNull(AppUpdater.feedUpdate(checked, "0.1.7+build.4"))
        val bootstrap = feed("stable", "0.1.8", windows.put("version", "0.1.8").toString())
        assertNull(AppUpdater.feedUpdate(AppUpdater.checkedFeed(bootstrap, AppUpdater.Channel.Stable, singleFeed = true), "0.1.6"))
    }

    @Test
    fun distributionRequiresTheRightReleaseForItsApk() {
        val wrongRepository = if (StoreLinks.REPO.endsWith("/thtbee/nectarlink")) "another" else "thtbee"
        for ((key, value) in listOf(
            "url" to "https://github.com/$wrongRepository/nectarlink/releases/download/v0.1.7-canary.1234abcd/Nectarlink-0.1.7-android.apk",
            "notes" to "${StoreLinks.RELEASES}/tag/v0.1.6",
            "name" to "Nectarlink-0.1.8-android.apk",
            "sha256" to "invalid",
            "size" to "0",
            "version" to null,
            "version" to "0.1.7+canary.1234abcd",
            "version" to "0.1.7+build.6",
        )) {
            val feed = feed("stable", "0.1.7+build.5", distributionApk().put(key, value).toString())
            assertTrue("$key = $value", runCatching { AppUpdater.checkedFeed(feed, AppUpdater.Channel.Stable, singleFeed = true) }.isFailure)
        }
    }

    @Test
    fun feedsMustMatchTheirChannel() {
        fun fails(block: () -> Unit) = assertTrue(runCatching(block).isFailure)
        fails { AppUpdater.checkedFeed(feed("stable", "0.1.5-nightly.7", ""), AppUpdater.Channel.Nightly) }
        fails { AppUpdater.checkedFeed(feed("nightly", "0.1.5", ""), AppUpdater.Channel.Nightly) }
        fails { AppUpdater.checkedFeed(feed("stable", "latest", ""), AppUpdater.Channel.Stable) }
        fails { AppUpdater.checkedFeed(feed("stable", "0.1.5", "").put("schema", 2), AppUpdater.Channel.Stable) }
    }

    @Test
    fun filesFromElsewhereAreDropped() {
        val files = listOf(
            apk("0.1.5", url = "https://evil.example/Nectarlink-0.1.5-android.apk"),
            apk("0.1.5", url = "${StoreLinks.RELEASES}/download/../../x.apk"),
        ).joinToString(",")
        val checked = AppUpdater.checkedFeed(feed("stable", "0.1.5", files), AppUpdater.Channel.Stable, singleFeed = false)
        assertEquals(0, checked.getJSONArray("files").length())
        assertNull(AppUpdater.feedUpdate(checked, "0.1.4"))
    }

    @Test
    fun scheduledChecksFollowTheChannelAndStopWhenTurnedOff() {
        val minute = 60L * 1000
        val hour = 60 * minute
        val now = 100 * 24 * hour
        assertTrue(AppUpdater.checkDue(true, AppUpdater.Channel.Stable, lastCheck = now - 24 * hour, now = now))
        assertFalse(AppUpdater.checkDue(true, AppUpdater.Channel.Stable, lastCheck = now - 23 * hour, now = now))
        assertTrue(AppUpdater.checkDue(true, AppUpdater.Channel.Nightly, lastCheck = now - hour, now = now))
        assertFalse(AppUpdater.checkDue(true, AppUpdater.Channel.Nightly, lastCheck = now - 59 * minute, now = now))
        assertTrue("never checked", AppUpdater.checkDue(true, AppUpdater.Channel.Stable, lastCheck = 0, now = now))
        // Off: never due, however long ago the last check was.
        assertFalse(AppUpdater.checkDue(false, AppUpdater.Channel.Stable, lastCheck = 0, now = now))
        assertFalse(AppUpdater.checkDue(false, AppUpdater.Channel.Nightly, lastCheck = now - 30 * 24 * hour, now = now))
    }

    @Test
    fun availableNotificationRespectsAutoUpdatesStoreAndDeduplication() {
        // Auto off + new version on GitHub build -> notify.
        assertTrue(
            AppUpdater.shouldNotifyAvailable(
                store = "github",
                enabled = true,
                autoInstall = false,
                version = "0.1.7-nightly.8",
                lastNotifiedVersion = null,
            ),
        )
        // Same version again -> no.
        assertFalse(
            AppUpdater.shouldNotifyAvailable(
                store = "github",
                enabled = true,
                autoInstall = false,
                version = "0.1.7-nightly.8",
                lastNotifiedVersion = "0.1.7-nightly.8",
            ),
        )
        // Newer version replaces the earlier notification -> notify.
        assertTrue(
            AppUpdater.shouldNotifyAvailable(
                store = "github",
                enabled = true,
                autoInstall = false,
                version = "0.1.7-nightly.9",
                lastNotifiedVersion = "0.1.7-nightly.8",
            ),
        )
        // Auto on -> no.
        assertFalse(
            AppUpdater.shouldNotifyAvailable(
                store = "github",
                enabled = true,
                autoInstall = true,
                version = "0.1.7-nightly.9",
                lastNotifiedVersion = null,
            ),
        )
        // Play and F-Droid builds never notify (their stores update the app).
        assertFalse(
            AppUpdater.shouldNotifyAvailable(
                store = "play",
                enabled = true,
                autoInstall = false,
                version = "0.1.7-nightly.9",
                lastNotifiedVersion = null,
            ),
        )
        assertFalse(
            AppUpdater.shouldNotifyAvailable(
                store = "fdroid",
                enabled = true,
                autoInstall = false,
                version = "0.1.7-nightly.9",
                lastNotifiedVersion = null,
            ),
        )
        // Debug / self-update disabled -> no.
        assertFalse(
            AppUpdater.shouldNotifyAvailable(
                store = "github",
                enabled = false,
                autoInstall = false,
                version = "0.1.7-nightly.9",
                lastNotifiedVersion = null,
            ),
        )
    }

    @Test
    fun recheckOnTapTakesNewerBuildAndFallsBackOnError() {
        val old = AppUpdater.Update(
            version = "0.1.7-nightly.8",
            notesUrl = "https://github.com/thtbee/nectarlink/releases/tag/v0.1.7-nightly.8",
            apkUrl = "https://github.com/thtbee/nectarlink/releases/download/v0.1.7-nightly.8/Nectarlink-0.1.7-nightly.8-android.apk",
            apkName = "Nectarlink-0.1.7-nightly.8-android.apk",
            sha256 = "a".repeat(64),
        )
        val newer = old.copy(
            version = "0.1.7-nightly.9",
            notesUrl = "https://github.com/thtbee/nectarlink/releases/tag/v0.1.7-nightly.9",
            apkUrl = "https://github.com/thtbee/nectarlink/releases/download/v0.1.7-nightly.9/Nectarlink-0.1.7-nightly.9-android.apk",
            apkName = "Nectarlink-0.1.7-nightly.9-android.apk",
            sha256 = "b".repeat(64),
        )

        val (picked, refreshed) = AppUpdater.resolveInstallUpdate(old, singleFeed = false) { AppUpdater.State.Available(newer) }
        assertEquals(AppUpdater.State.Available(newer), picked)
        assertTrue(refreshed)

        var sawError = false
        val (kept, refreshedErr) = AppUpdater.resolveInstallUpdate(old, singleFeed = false, onError = { sawError = true }) {
            throw IOException("offline")
        }
        assertEquals(AppUpdater.State.Available(old), kept)
        assertFalse(refreshedErr)
        assertTrue(sawError)

        val (keptNull, refreshedNull) = AppUpdater.resolveInstallUpdate(old, singleFeed = false) { AppUpdater.State.UpToDate }
        assertEquals(AppUpdater.State.Available(old), keptNull)
        assertFalse(refreshedNull)
    }

    @Test
    fun distributionInstallRequiresAFreshOffer() {
        val feed = feed("stable", "0.1.7+build.5", distributionApk().toString())
        val update = AppUpdater.feedUpdate(AppUpdater.checkedFeed(feed, AppUpdater.Channel.Stable, singleFeed = true), "0.1.7+build.1")!!
        for (result in listOf(AppUpdater.State.NoApk, AppUpdater.State.UpToDate, AppUpdater.State.Available(update))) {
            val (selection, refreshed) = AppUpdater.resolveInstallUpdate(update, singleFeed = true) { result }
            assertEquals(result, selection)
            assertTrue(refreshed)
        }
        val (failed, refreshed) = AppUpdater.resolveInstallUpdate(update, singleFeed = true) { throw IOException("invalid feed") }
        assertTrue(failed is AppUpdater.State.Failed)
        assertNull((failed as AppUpdater.State.Failed).update)
        assertFalse(refreshed)
    }

    @Test
    fun theChannelComesFromTheVersion() {
        assertEquals(AppUpdater.Channel.Nightly, AppUpdater.channelOf("0.1.5-nightly.3"))
        assertEquals(AppUpdater.Channel.Stable, AppUpdater.channelOf("0.1.5"))
        assertFalse(AppUpdater.isPlainName("../x.apk"))
        assertTrue(AppUpdater.isPlainName("Nectarlink-0.1.5-android.apk"))
    }

    @Test
    fun readsTheFullSizeFromContentRange() {
        assertEquals(49_362_916L, AppUpdater.rangeTotal("bytes 1048576-49362915/49362916"))
        assertNull(AppUpdater.rangeTotal("bytes 0-99/*"))
        assertNull(AppUpdater.rangeTotal(null))
        assertNull(AppUpdater.rangeTotal("garbage"))
    }

    private val now = 1_800_000_000L
    private val day = 24L * 3600

    private fun stamp(seq: Long, signedAt: Long = seq) = AppUpdater.Stamp(seq, signedAt)

    @Test
    fun aFeedSaysWhenItWasSigned() {
        val stamped = feed("nightly", "0.1.7-nightly.3", apk("0.1.7-nightly.3")).put("seq", now).put("signed_at", now + 1)
        val checked = AppUpdater.checkedFeed(stamped, AppUpdater.Channel.Nightly, singleFeed = false)
        assertEquals(AppUpdater.Stamp(now, now + 1), AppUpdater.stampOf(checked))
        // Feeds from before stamps, and stamps that aren't whole seconds, have none.
        assertEquals(AppUpdater.Stamp(null, null), AppUpdater.stampOf(feed("stable", "0.1.6", "")))
        val odd = feed("stable", "0.1.6", "").put("seq", "12").put("signed_at", 1.5)
        assertEquals(AppUpdater.Stamp(null, null), AppUpdater.stampOf(odd))
        assertEquals(AppUpdater.Stamp(null, null), AppUpdater.stampOf(feed("stable", "0.1.6", "").put("seq", -1)))
        // Parsed from text, as a feed is: a stamp past 2038 is a Long.
        val text = """{"seq":4102444800,"signed_at":4102444800}"""
        assertEquals(AppUpdater.Stamp(4_102_444_800L, 4_102_444_800L), AppUpdater.stampOf(org.json.JSONObject(text)))
    }

    @Test
    fun aFeedOlderThanOneTakenIsRefused() {
        val max = AppUpdater.NIGHTLY_MAX_AGE
        assertEquals(AppUpdater.Freshness.Replayed(now - 60, now), AppUpdater.freshness(stamp(now - 60), now, now, max))
        // The same feed again, or a newer one: news.
        assertEquals(AppUpdater.Freshness.Fresh, AppUpdater.freshness(stamp(now), now, now, max))
        assertEquals(AppUpdater.Freshness.Fresh, AppUpdater.freshness(stamp(now + 5), now, now, max))
        // Nothing taken yet: anything goes.
        assertEquals(AppUpdater.Freshness.Fresh, AppUpdater.freshness(stamp(1, now), null, now, max))
        // A replay is said before staleness.
        assertEquals(
            AppUpdater.Freshness.Replayed(now - 400 * day, now),
            AppUpdater.freshness(stamp(now - 400 * day), now, now, AppUpdater.STABLE_MAX_AGE),
        )
    }

    @Test
    fun aFeedSignedLongAgoIsNoUpdateKnown() {
        val stable = AppUpdater.maxAgeSeconds(AppUpdater.Channel.Stable)
        val nightly = AppUpdater.maxAgeSeconds(AppUpdater.Channel.Nightly)
        assertEquals(180 * day, stable)
        assertEquals(60 * day, nightly)
        assertEquals(AppUpdater.Freshness.Fresh, AppUpdater.freshness(stamp(now - 179 * day), null, now, stable))
        assertEquals(AppUpdater.Freshness.Stale(181), AppUpdater.freshness(stamp(now - 181 * day), null, now, stable))
        assertEquals(AppUpdater.Freshness.Fresh, AppUpdater.freshness(stamp(now - 59 * day), null, now, nightly))
        assertEquals(AppUpdater.Freshness.Stale(61), AppUpdater.freshness(stamp(now - 61 * day), null, now, nightly))
        // A phone clock behind the signer's: nothing is stale.
        assertEquals(AppUpdater.Freshness.Fresh, AppUpdater.freshness(stamp(now + day), null, now, nightly))
    }

    @Test
    fun unstampedFeedAcceptedOnlyBeforeStampedSeenAndHighestOnlyGrows() {
        val none = AppUpdater.Stamp(null, null)
        // Before any stamped feed has been taken, an unstamped feed is still accepted.
        assertEquals(AppUpdater.Freshness.Fresh, AppUpdater.freshness(none, null, now, AppUpdater.NIGHTLY_MAX_AGE))
        // Once a highest sequence number exists, a missing seq is refused (even if signedAt is set or old).
        assertEquals(AppUpdater.Freshness.Replayed(0L, now), AppUpdater.freshness(none, now, now, AppUpdater.NIGHTLY_MAX_AGE))
        assertEquals(
            AppUpdater.Freshness.Replayed(0L, now),
            AppUpdater.freshness(AppUpdater.Stamp(null, now), now, now, AppUpdater.NIGHTLY_MAX_AGE),
        )
        assertEquals(
            AppUpdater.Freshness.Replayed(0L, now),
            AppUpdater.freshness(AppUpdater.Stamp(null, now - 100 * day), now, now, AppUpdater.NIGHTLY_MAX_AGE),
        )
        assertEquals(now, AppUpdater.highestAfter(none, now))
        assertNull(AppUpdater.highestAfter(none, null))
        assertEquals(now, AppUpdater.highestAfter(stamp(now), null))
        assertEquals(now + 1, AppUpdater.highestAfter(stamp(now + 1), now))
        assertEquals(now, AppUpdater.highestAfter(stamp(now - 1), now))
    }
}
