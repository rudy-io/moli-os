package org.moli.auto

import android.content.Context
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.media.MediaPlayer

class ToyAudio(private val context: Context) {
    private val audio = context.getSystemService(Context.AUDIO_SERVICE) as AudioManager
    private var player: MediaPlayer? = null
    private val attrs = AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA).setContentType(AudioAttributes.CONTENT_TYPE_MUSIC).build()
    private val focus = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT_MAY_DUCK).setAudioAttributes(attrs).setOnAudioFocusChangeListener { if (it < 0) stop() }.build()
    fun play(name: String) {
        if (name !in setOf("chime", "space", "bubble", "applause")) return
        stop()
        if (audio.requestAudioFocus(focus) != AudioManager.AUDIOFOCUS_REQUEST_GRANTED) return
        runCatching { context.assets.openFd("sounds/$name.wav").use { asset ->
            player = MediaPlayer().apply { setAudioAttributes(attrs); setDataSource(asset.fileDescriptor, asset.startOffset, asset.length); setVolume(.35f,.35f); setOnCompletionListener { stop() }; prepare(); start() }
        } }.onFailure { stop() }
    }
    fun stop() { player?.release(); player = null; audio.abandonAudioFocusRequest(focus) }
}
