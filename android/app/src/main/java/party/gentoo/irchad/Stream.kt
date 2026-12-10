package party.gentoo.irchad

import androidx.compose.ui.platform.UriHandler
import io.livekit.android.AudioOptions
import io.livekit.android.AudioType
import io.livekit.android.ConnectOptions
import io.livekit.android.LiveKit
import io.livekit.android.LiveKitOverrides
import io.livekit.android.RoomOptions
import io.livekit.android.events.RoomEvent
import io.livekit.android.events.collect
import io.livekit.android.room.Room
import io.livekit.android.room.track.RemoteAudioTrack
import io.livekit.android.room.track.RemoteTrackPublication
import io.livekit.android.room.track.Track
import io.livekit.android.room.track.VideoTrack
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import party.gentoo.irchad.core.parseWatchLink

/** The streamer's call-room attribute naming their stream's room (D88). */
private const val STREAM = "stream"
/** The call's audio, in a stream's room, when the streamer sends it (D88). */
private const val CALL_AUDIO = "call-audio"
/** D14: an identity from the server is shown, so it's kept short. */
private const val MAX_IDENTITY = 64

/** A public stream watched from its link: who streams, and their screen once subscribed. */
data class StreamState(val streamer: String, val screen: VideoTrack? = null)

/**
 * Watches a public stream from its link (D119), in a room of its own, apart
 * from any call: the screen, its app audio, and the call's audio unless we're
 * in that call already. Watch-only, so no mic and no foreground service.
 */
class Streams(private val app: IrChad) {
    /** `null` while not watching. */
    val state = MutableStateFlow<StreamState?>(null)

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private var room: Room? = null
    private var job: Job? = null
    /** The stream room we asked a token for. */
    private var asked: String? = null
    private var callAudio = true

    /**
     * A public stream's link on a network we're signed in to: asks for a
     * token and returns true. False for any other link, for the browser.
     */
    fun open(url: String): Boolean {
        val link = parseWatchLink(url) ?: return false
        if (app.client.networks().none { it.network == link.origin }) return false
        asked = link.room
        app.client.watchStream(link.origin, link.room)
        return true
    }

    /** The answer to [open]; from a core thread. */
    fun gotToken(name: String, url: String?, token: String?, error: String?) {
        scope.launch {
            if (name != asked) return@launch
            asked = null
            if (url == null || token == null) {
                app.notices.tryEmit("Couldn't open the stream: ${error ?: "no token"}")
                return@launch
            }
            start(name, url, token)
        }
    }

    private suspend fun start(name: String, url: String, token: String) {
        stop()
        app.calls.watch(null)
        val call = app.calls.room()
        // A stream from our own call: we hear the call already.
        callAudio = call == null || (call.remoteParticipants.values + call.localParticipant)
            .none { it.attributes[STREAM] == name }
        // Outside a call it's a video, not a call: the media stream and the speaker.
        val audio = if (call == null) AudioOptions(audioOutputType = AudioType.MediaAudioType()) else null
        val r = LiveKit.create(
            app, RoomOptions(adaptiveStream = true),
            LiveKitOverrides(okHttpClient = app.calls.http, audioOptions = audio),
        )
        room = r
        job = scope.launch {
            r.events.collect { ev ->
                when (ev) {
                    is RoomEvent.Disconnected -> {
                        if (room === r) ended()
                        return@collect
                    }
                    is RoomEvent.ParticipantDisconnected ->
                        if (ev.participant.identity?.value?.take(MAX_IDENTITY) == state.value?.streamer) {
                            ended()
                            return@collect
                        }
                    is RoomEvent.TrackPublished -> subscribe(r)
                    is RoomEvent.TrackSubscribed -> volumes(r)
                    else -> {}
                }
                refresh(r)
            }
        }
        try {
            r.connect(url, token, ConnectOptions(autoSubscribe = false))
        } catch (e: Exception) {
            if (room === r) {
                stop()
                app.notices.tryEmit("Couldn't open the stream: ${e.message}")
            }
            return
        }
        // Viewers are hidden, so whoever's there is the streamer.
        val streamer = r.remoteParticipants.values
            .firstNotNullOfOrNull { p -> p.identity?.value?.take(MAX_IDENTITY)?.takeIf { it.isNotEmpty() } }
        if (streamer == null) {
            stop()
            app.notices.tryEmit("This stream has ended.")
            return
        }
        state.value = StreamState(streamer)
        subscribe(r)
        refresh(r)
    }

    private fun ended() {
        stop()
        app.notices.tryEmit("The stream ended.")
    }

    /** Stops watching. */
    fun stop() {
        job?.cancel()
        job = null
        room?.let {
            it.disconnect()
            it.release()
        }
        room = null
        state.value = null
        app.calls.frame.value = null
    }

    /** The screen and its audio, and the call's audio when [callAudio]. */
    private fun subscribe(r: Room) {
        for (p in r.remoteParticipants.values) {
            for (pub in p.trackPublications.values) {
                pub as? RemoteTrackPublication ?: continue
                val want = when (pub.source) {
                    Track.Source.SCREEN_SHARE, Track.Source.SCREEN_SHARE_AUDIO -> pub.name != CALL_AUDIO
                    Track.Source.UNKNOWN -> callAudio && pub.name == CALL_AUDIO
                    else -> false
                }
                if (want != pub.isDesired) pub.setSubscribed(want)
            }
        }
    }

    /** The streamer's screen-share volume, as set for them in calls, for all of it. */
    private fun volumes(r: Room) {
        val who = state.value?.streamer ?: return
        val v = app.settings.volume(who, true).toDouble()
        for (p in r.remoteParticipants.values) {
            for (pub in p.trackPublications.values) (pub.track as? RemoteAudioTrack)?.setVolume(v)
        }
    }

    private fun refresh(r: Room) {
        if (room !== r) return
        val s = state.value ?: return
        val screen = r.remoteParticipants.values
            .firstOrNull { it.identity?.value?.take(MAX_IDENTITY) == s.streamer }
            ?.trackPublications?.values
            ?.firstOrNull { it.source == Track.Source.SCREEN_SHARE }?.track as? VideoTrack
        if (screen !== s.screen) state.value = s.copy(screen = screen)
    }

    /** Lets the viewer attach a renderer. */
    fun room(): Room? = room
}

/** Opens public stream links in the app (D119), and anything else as before. */
class WatchLinks(private val app: IrChad, private val next: UriHandler) : UriHandler {
    override fun openUri(uri: String) {
        if (!app.streams.open(uri)) next.openUri(uri)
    }
}
