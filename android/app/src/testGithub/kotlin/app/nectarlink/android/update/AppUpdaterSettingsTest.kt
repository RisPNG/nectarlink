// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission: LICENSES/APP-STORE-EXCEPTION.md
package app.nectarlink.android.update

import android.app.Application
import android.content.Context
import app.nectarlink.android.BuildConfig
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode

@RunWith(RobolectricTestRunner::class)
@Config(application = Application::class, sdk = [35])
@ConscryptMode(ConscryptMode.Mode.OFF)
class AppUpdaterSettingsTest {
    @Test
    fun anExistingInstallKeepsItsChoicesButOnlyFollowsSupportedChannels() {
        val context = RuntimeEnvironment.getApplication()
        context.getSharedPreferences("updates", Context.MODE_PRIVATE).edit()
            .putString("channel", "nightly").putBoolean("autoInstall", false).apply()
        val updater = AppUpdater(context)
        val expected = if (BuildConfig.SINGLE_FEED) AppUpdater.Channel.Stable else AppUpdater.Channel.Nightly
        assertEquals(expected, updater.channel.value)
        assertFalse(updater.autoInstall.value)
        updater.setChannel(AppUpdater.Channel.Nightly)
        assertEquals(expected, updater.channel.value)
    }

    @Test
    fun automaticInstallationFollowsCurrentSettingsAndPermission() {
        val context = RuntimeEnvironment.getApplication()
        val permissions = shadowOf(context.packageManager)
        permissions.setCanRequestPackageInstalls(true)
        val updater = AppUpdater(context)
        val channel = updater.channel.value
        assertTrue(updater.canAutoInstall(channel))
        assertFalse(updater.canAutoInstall(AppUpdater.Channel.entries.first { it != channel }))
        updater.setAutoCheck(false)
        assertFalse(updater.canAutoInstall(channel))
        updater.setAutoCheck(true)
        updater.setAutoInstall(false)
        assertFalse(updater.canAutoInstall(channel))
        updater.setAutoInstall(true)
        assertTrue(updater.canAutoInstall(channel))
        permissions.setCanRequestPackageInstalls(false)
        assertFalse(updater.canAutoInstall(channel))
    }
}
