// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission: LICENSES/APP-STORE-EXCEPTION.md
import QtQuick
import app.nectarlink

// Where calls through this PC play (#1811), chosen from Settings or Home.
Sheet {
    id: sheet
    // The system's choices, then this PC's outputs, as the Calls section's row lists them.
    readonly property var speakers: {
        const all = [{ id: "", name: qsTranslate("SettingsPage", "System default") }]
        if (PhoneCall.callsDevice.length > 0)
            all.push({ id: PhoneCall.callsDevice, name: qsTranslate("SettingsPage", "Windows' device for calls") })
        try { return all.concat(JSON.parse(PhoneCall.callSpeakers)) } catch (e) { return all }
    }
    cardWidth: 440
    Column {
        width: parent.width
        spacing: 12
        Txt { width: parent.width; text: qsTranslate("SettingsPage", "Speaker for calls"); role: "headline"; wrapMode: Text.WordWrap }
        Txt {
            width: parent.width
            muted: true
            wrapMode: Text.WordWrap
            text: qsTranslate("SettingsPage", "If the one you choose isn't there, the call stays on your phone.")
        }
        Repeater {
            model: sheet.speakers
            delegate: Button {
                required property var modelData
                readonly property bool chosen: modelData.id === PhoneCall.callSpeaker
                width: parent.width
                variant: chosen ? "tonal" : "text"
                iconPath: chosen ? Icons.check : Icons.speaker
                text: modelData.name
                onClicked: {
                    PhoneCall.chooseCallSpeaker(modelData.id)
                    sheet.close()
                }
            }
        }
        Row {
            anchors.right: parent.right
            Button { variant: "text"; text: qsTranslate("SettingsPage", "Close"); onClicked: sheet.close() }
        }
    }
}
