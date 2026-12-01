---
layout: ../../layouts/Docs.astro
title: Phones and tablets
description: "What's different about IrChad on Android and iOS: installing, notifications, and what phones can't do yet."
order: 6
---

The phone apps do chat, encrypted DMs, voice, and watching screen shares. Your phone and your PC are the same account, so you **Log in** with the account you already have.

## Android

**Install:** download the APK from the [home page](/#download), or add IrChad to [Obtainium](https://obtainium.imranr.dev) to get updates. Needs Android 10 or newer.

**Google Play beta:** see [Join the Android beta](/beta).

**Join:** tap **Open in IrChad** on an invite page, or paste the link in the app.

### Notifications

Android closes an app's connection in the background, so the app asks once how you want notifications. Change it later from the gear in the drawer.

| Choice | How it works |
|---|---|
| **Push** | The network sends notifications through a UnifiedPush app such as [ntfy](https://ntfy.sh), which you install separately. Phones with Google Play services can also push through Google, with nothing to install; with both, pick one in the settings. Best for battery. Only DMs and mentions are pushed, and the text is encrypted so ntfy or Google can't read it. |
| **Stay connected** | IrChad keeps its own connection open, with a permanent notification. Uses more battery. Not in the Play Store build. |
| **Off** | No notifications while the app is closed. You catch up when you open it. |

A push for an encrypted DM says "🔒 Encrypted message, open IrChad to read". The text is decrypted when you open the app.

> **Server setting:** push needs `ircd.yaml` → `webpush.enabled: true`. `webpush.delay` sets the delay below; ergo's default is `0s`, which pushes everything at once.

#### Push while you're at the desktop

The network holds each push for its **webpush delay**, then sends it only if you haven't read that conversation on another device yet.
The desktop app counts a conversation as read when it's open, scrolled to the bottom, and the window has focus.
So for a DM or mention, depending on what the desktop is doing:

| The desktop app when it arrives | Desktop notifies | Phone notifies (Push) |
|---|---|---|
| Conversation open, scrolled to the bottom, window focused | No | No |
| Conversation open but scrolled up, window focused | No | After the delay, unless you scroll to the bottom first |
| Conversation open and on screen, another app focused | No | After the delay, unless you click into IrChad first |
| Another conversation open, or window minimized or covered | Yes, right away | After the delay, unless you open the conversation first |
| Closed | — | After the delay |

With **Stay connected**, the phone doesn't use push, so it notifies right away whatever the desktop is doing.

## iOS and iPadOS

**Install:** [Join the Beta](https://testflight.apple.com/join/BxPAUTfd) on TestFlight. Needs iOS 18 or newer.

**Join:** tap **Open in IrChad** on an invite page, or paste the link in the app.

Until push support is built, it notifies only during a call or just after you leave the app.

## What phones don't do

| Feature | On phones |
|---|---|
| Sharing your screen or camera | No. Watching works, with pinch to zoom and picture-in-picture. |
| Whisper | You hear whispers, but can't send them |
| Soundboard | Works. Others hear your clips at your voice volume, not their soundboard volume. |
| Activity (game, music) | No |
| Panes, quick switcher, text size | No. The system's font size applies. |
| Choosing a microphone | Android and iOS pick it with the audio route (speaker, earpiece, Bluetooth) |

Everything in [Chat](/docs/chat) otherwise applies. Where desktop says hover or right-click, long-press the message or person.
