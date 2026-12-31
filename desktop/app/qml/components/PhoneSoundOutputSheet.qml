// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission: LICENSES/APP-STORE-EXCEPTION.md
import QtQuick
import app.nectarlink

// Picks the output a phone's sound plays on.
Sheet {
    id: phoneSoundOutputSheet

    property var devices: []
    readonly property string output: devices.some(device => device.id === Preferences.phoneSoundOutput)
        ? Preferences.phoneSoundOutput : ""
    cardWidth: 440
    function choose() {
        devices = JSON.parse(MediaList.phoneSoundOutputs())
        open()
    }

    Column {
        width: parent.width
        spacing: 12
        Txt { width: parent.width; text: qsTranslate("HomePage", "Phone sound output"); role: "headline"; wrapMode: Text.WordWrap }
        Repeater {
            model: [{ id: "", name: qsTranslate("HomePage", "System default") }].concat(phoneSoundOutputSheet.devices)
            delegate: Button {
                required property var modelData
                readonly property bool selected: modelData.id === phoneSoundOutputSheet.output
                width: parent.width
                variant: selected ? "tonal" : "text"
                iconPath: selected ? Icons.check : Icons.speaker
                text: modelData.name
                Accessible.checkable: true
                Accessible.checked: selected
                onClicked: {
                    Preferences.choosePhoneSoundOutput(modelData.id)
                    phoneSoundOutputSheet.close()
                }
            }
        }
        Row {
            anchors.right: parent.right
            Button { variant: "text"; text: qsTranslate("HomePage", "Close"); onClicked: phoneSoundOutputSheet.close() }
        }
    }
}
