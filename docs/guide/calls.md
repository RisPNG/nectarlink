# Calls

The **Calls** page on your PC lets you see incoming phone calls with caller ID, answer or decline them from your desk, dial numbers from a keypad, browse your recent call history and contacts, and control active calls.

<p align="center">
  <img src="images/calls-page.png" alt="Calls page on Windows showing recent call history, contacts, and dialer keypad" width="760">
</p>

## What You Need

| Requirement | Details |
| :--- | :--- |
| **Android Permissions** | **Calls on your PC** (`READ_PHONE_STATE`, `READ_CALL_LOG`, `ANSWER_PHONE_CALLS`, `CALL_PHONE`) and **Contacts on your PC** (`READ_CONTACTS`) in **Settings › Permissions › Calls, contacts and messages**. |
| **Android Power Level** | `Standard` for incoming call alerts, caller ID, answer, decline, hang up, call log, dialer, and volume control. `Elevated` (on Android 12+) enables in-call **Mute**, **Speakerphone**, **Hold**, and **Keypad (DTMF)** controls from the PC. On compatible phones running Android 13 or newer, it also lets you talk through a Windows or Linux PC. |
| **Per-Device Toggles** | **Calls** and **Contacts** (both enabled by default in **Settings › Devices** on the PC). |
| **Network** | Local network, USB cable, or **Connect over mobile data**. |

On the PC, **Home > Phone controls** shows whether Elevated is on for the connected phone. On Android, tap the Elevated status at the top of **Home** to find **Wireless debugging** in Android settings. The shortcut opens Developer options when Android does not expose a direct shortcut. Use **Settings > Permissions > Control from your PC** in NectarLink for first-time Elevated setup or to see how the active helper started. Wireless debugging and USB debugging can both start the helper. NectarLink sends call controls and PC call audio over its paired connection.

Basic cellular call controls work in Standard mode. WhatsApp call alerts and controls use the app's notifications and need notification access. Two-way call audio through your PC is available for cellular calls on compatible phones with Elevated running.

## Step-by-Step Use

### Handling Incoming Calls on Your PC

1. When your phone rings, NectarLink displays an incoming call banner on your PC (and expands `Nectar Island` if enabled) showing the caller's name, phone number, and contact photo.
2. If **Pause media during calls** is enabled in **Settings › Camera & Audio**, any music or video playing on your PC pauses automatically while the phone is ringing or in a call, and resumes when the call ends.
3. From the incoming call banner on your PC, you can:
   - Click **Answer** to pick up the call on your phone.
   - Click **Decline** to send the caller to voicemail.
   - Click **Silence** to mute the ringer without declining the call.

### Controlling an Active Call

While a call is active on your phone, the call bar on your PC shows the live call timer and provides controls based on your phone's power level:

- **At `Standard` or `Assist`**: You can see the active call duration, adjust the call volume, and click **Hang up** to end the call.
- **At `Elevated` (Android 12 and newer)**: Additional in-call controls appear on the PC card, allowing you to toggle **Mute**, switch the phone to **Speaker** (speakerphone), place the call on **Hold**, or open the in-call **Keypad** to send DTMF tones for automated phone menus.

### Placing a Call from Your PC

1. Open **Calls** in the left navigation bar on your PC.
2. You can start a call in three ways:
   - **From the Keypad**: Type or paste a phone number into the dialer keypad (or press number keys on your keyboard) and click **Call**.
   - **With two SIMs**: Pick the SIM under **Call with** next to the keypad. The PC remembers it for that phone and uses it for every call it starts, so the phone doesn't stop to ask which SIM.
   - **From Contacts**: Search your synced phone contacts (favorites appear at the top) and click the call button next to any number.
   - **From Recent Calls**: Click any entry in your recent call history to call back or open a text conversation with that person.
3. Your phone places the cellular call immediately.

### Browsing Call History

The **Calls** page groups your phone's recent incoming, outgoing, and missed calls by day. Missed calls are highlighted in red and summarized on your PC's Home screen until viewed. The **Calls** item in the left rail shows a badge with the number of missed calls you haven't looked at, and it goes away when you open the page. A voicemail notification from your phone appears in the notification feed like any other notification.

<a id="talking-through-your-pc-windows"></a>

### Talking Through Your PC

With `Elevated` on Android 13 or newer, the call in progress can move to your PC: click **On PC** on the call card or in Nectar Island. You hear the other person from your PC's speakers or headphones and talk into its microphone, over NectarLink's own encrypted connection, without Bluetooth. Your phone shows a notification that the call's sound is on your PC; tap **Back to phone** there, or click **On PC** again on the PC, to move it back. A call you answer or dial from the PC moves there on its own. Turn on **Phone sound on this PC** to route calls you answer or dial on the phone too. If the connection drops, a call routed to the PC returns there when you reconnect. The call stays on the phone if you moved it there yourself. When the call ends, everything goes back on its own.

Use headphones to keep your PC microphone from picking up the caller through its speakers.

Calls use the default communications microphone on Windows and the default audio input on Linux. Pick another input under **Settings › Camera & Audio › Microphone for calls**. Changes also apply during a call.

On Windows, use **Output for calls** and **Call volume** in **Home › Phone controls** or **Settings › Camera & Audio › Calls through this PC**. You can set them before a call or change them while it plays on the PC. The call card's volume buttons adjust this same PC level while the call is routed there. Phone media and the phone's own volume have separate controls. **System default** uses the Windows default playback device. NectarLink also uses that device if the selected output is disconnected or unavailable.

If Windows' default communications microphone is off or missing, NectarLink uses the default microphone instead. If NectarLink says Windows keeps it off the microphone, turn on **Settings › Privacy & security › Microphone › Let desktop apps access your microphone** in Windows.

Whether your phone allows this is up to its maker: the phone's audio system must let apps reach the call (Android calls this call audio interception). It works on Google Pixel phones. NectarLink checks this when Elevated starts; on a phone that doesn't allow it, the PC shows no **On PC** button. Details are in [`docs/research/hfp.md`](../research/hfp.md).

On Linux, microphone capture uses the PulseAudio tools (`pactl` and `parec`) or the PipeWire tools (`wpctl` and `pw-record`). Bluetooth hands-free remains available when the phone does not support call audio over the encrypted connection.

## What the Options Do

- **Calls toggle** (`Settings › Devices` on PC, **On** by default): Enables caller ID, call log sync, incoming call alerts, and call control for that phone.
- **Contacts toggle** (`Settings › Devices` on PC, **On** by default): Syncs your phone's contacts so caller ID and the dialer show names and photos.
- **Pause media during calls** (`Settings › Camera & Audio` on PC, **On** by default): Automatically pauses active Windows media playback when a call rings or connects on your phone, and resumes playback when the call finishes unless you manually changed playback in the meantime.
- **Island triggers › Calls** (`Settings › General` on PC, **On** by default when `Nectar Island` is enabled): Shows incoming and active phone calls inside the top-of-screen `Nectar Island` pill.

## Data and Privacy

- **Where data travels**: Call state changes, caller ID metadata, recent call log entries, and contact records travel directly between your phone and PC over your end-to-end encrypted QUIC connection.
- **Where data stays**: Recent call logs and contacts are read live from your phone and held in memory on the PC during your session. NectarLink never records call audio: when a call sounds on your PC, its sound only passes through while the call goes on.

## Limits

- **Talking through your PC** works on Windows, macOS and Linux. It requires `Elevated` on Android 13 or newer and a phone whose audio system supports call interception. On a Mac, allow NectarLink to use the microphone when prompted. You can also grant access under **System Settings › Privacy & Security › Microphone**. Calls play through the Mac's current sound output.
- **In-Call Mute, Hold, Speaker, and DTMF Keypad**: Standard Android permissions allow third-party apps to answer and end calls (`TelecomManager`), but muting the microphone, toggling speakerphone, holding a call, and sending DTMF tones during a cellular call require `Elevated` on Android 12 or newer unless the app replaces your default phone dialer.
- **Dual-SIM Selection**: When you place a call from the PC on a dual-SIM phone, Android uses the default calling SIM configured in your phone's SIM settings (or prompts on the phone if your SIM preference is set to "Ask every time").
