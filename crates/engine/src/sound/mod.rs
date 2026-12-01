use common::{
    Vec2,
    coords::IsoPointF32,
    hash::{self, StringHash},
    time::Seconds,
};
use proc_macros::DrawDebugUi;
use serde::{Deserialize, Serialize};

use crate::file_sys::paths::PathRef;

// ----------------------------------------------
// Internal backend implementations
// ----------------------------------------------

// Kira
#[cfg(feature = "desktop")]
mod kira;
#[cfg(feature = "desktop")]
type SoundSystemBackendImpl = kira::KiraSoundSystemBackend;
#[cfg(feature = "desktop")]
type SoundAssetRegistryImpl = kira::KiraSoundAssetRegistry;

// Web Audio
#[cfg(feature = "web")]
mod web_audio;
#[cfg(feature = "web")]
type SoundSystemBackendImpl = web_audio::WebAudioSoundSystemBackend;
#[cfg(feature = "web")]
type SoundAssetRegistryImpl = web_audio::WebAudioSoundAssetRegistry;

// ----------------------------------------------
// SoundKey
// ----------------------------------------------

pub trait SoundKey {
    fn new(hash: StringHash) -> Self;
    fn invalid() -> Self;
    fn is_valid(&self) -> bool;
}

macro_rules! declare_sound_keys {
    ($($struct_name:ident),* $(,)?) => {
        $(
            #[derive(Copy, Clone)]
            pub struct $struct_name {
                hash: StringHash,
            }

            impl SoundKey for $struct_name {
                #[inline]
                fn new(hash: StringHash) -> Self {
                    Self { hash }
                }

                #[inline]
                fn invalid() -> Self {
                    Self { hash: hash::NULL_HASH }
                }

                #[inline]
                fn is_valid(&self) -> bool {
                    self.hash != hash::NULL_HASH
                }
            }
        )*
    };
}

declare_sound_keys! {
    SfxSoundKey,
    AmbienceSoundKey,
    MusicSoundKey,
    NarrationSoundKey,
}

// ----------------------------------------------
// SoundKind
// ----------------------------------------------

#[repr(u8)]
#[derive(Copy, Clone, PartialEq, Eq)]
pub enum SoundKind {
    Sfx,
    Ambience,
    SpatialAmbience,
    Music,
    Narration,
}

// ----------------------------------------------
// SoundHandle
// ----------------------------------------------

#[derive(Copy, Clone)]
pub struct SoundHandle {
    kind: SoundKind,
    index: u32,
    generation: u32,
}

impl SoundHandle {
    #[inline]
    fn new(kind: SoundKind, index: usize, generation: u32) -> Self {
        debug_assert!(index < u32::MAX as usize); // Reserved for invalid.
        debug_assert!(generation != 0);
        Self { kind, index: index.try_into().expect("SoundHandle index cannot fit in a u32!"), generation }
    }

    #[inline]
    pub fn invalid(kind: SoundKind) -> Self {
        Self { kind, index: u32::MAX, generation: 0 }
    }

    #[inline]
    pub fn is_valid(&self) -> bool {
        self.index < u32::MAX && self.generation != 0
    }
}

// ----------------------------------------------
// SoundGlobalSettings
// ----------------------------------------------

#[derive(Copy, Clone, PartialEq, DrawDebugUi, Serialize, Deserialize)]
#[serde(default)] // Missing fields get defaults from SoundGlobalSettings::default().
pub struct SoundGlobalSettings {
    // Every kind's volume is its own master volume times this one.
    #[debug_ui(edit, widget = "slider", min = "0", max = "1")]
    pub master_volume: f32,

    // Master volumes:
    #[debug_ui(edit, widget = "slider", min = "0", max = "1")]
    pub spatial_master_volume: f32,

    #[debug_ui(edit, widget = "slider", min = "0", max = "1")]
    pub ambience_master_volume: f32,

    #[debug_ui(edit, widget = "slider", min = "0", max = "1")]
    pub music_master_volume: f32,

    #[debug_ui(edit, widget = "slider", min = "0", max = "1")]
    pub narration_master_volume: f32,

    #[debug_ui(edit, widget = "slider", min = "0", max = "1", separator)]
    pub sfx_master_volume: f32,

    // Cutoff distance from the camera where we mute spatial sounds.
    #[debug_ui(edit, widget = "slider", min = "0", max = "1000")]
    pub spatial_cutoff_distance: f32,
    #[debug_ui(edit, widget = "slider", min = "0", max = "10", separator)]
    pub spatial_transition_secs: Seconds,

    // Fade times:
    #[debug_ui(edit, widget = "slider", min = "0", max = "10")]
    pub spatial_fade_in_secs: Seconds,
    #[debug_ui(edit, widget = "slider", min = "0", max = "10")]
    pub spatial_fade_out_secs: Seconds,

    #[debug_ui(edit, widget = "slider", min = "0", max = "10")]
    pub ambience_fade_in_secs: Seconds,
    #[debug_ui(edit, widget = "slider", min = "0", max = "10")]
    pub ambience_fade_out_secs: Seconds,

    #[debug_ui(edit, widget = "slider", min = "0", max = "10")]
    pub music_fade_in_secs: Seconds,
    #[debug_ui(edit, widget = "slider", min = "0", max = "10")]
    pub music_fade_out_secs: Seconds,

    #[debug_ui(edit, widget = "slider", min = "0", max = "10")]
    pub narration_fade_in_secs: Seconds,
    #[debug_ui(edit, widget = "slider", min = "0", max = "10")]
    pub narration_fade_out_secs: Seconds,

    #[debug_ui(edit, widget = "slider", min = "0", max = "10")]
    pub sfx_fade_in_secs: Seconds,
    #[debug_ui(edit, widget = "slider", min = "0", max = "10")]
    pub sfx_fade_out_secs: Seconds,
}

impl Default for SoundGlobalSettings {
    fn default() -> Self {
        Self {
            master_volume: 1.0,

            // Master volumes:
            spatial_master_volume: 1.0,
            ambience_master_volume: 1.0,
            music_master_volume: 1.0,
            narration_master_volume: 1.0,
            sfx_master_volume: 1.0,

            // Spatial ambience:
            spatial_cutoff_distance: 500.0,
            spatial_transition_secs: 0.5,

            // Fade times:
            spatial_fade_in_secs: 1.0,
            spatial_fade_out_secs: 2.0,
            ambience_fade_in_secs: 1.0,
            ambience_fade_out_secs: 2.0,
            music_fade_in_secs: 1.0,
            music_fade_out_secs: 3.0,
            narration_fade_in_secs: 1.0,
            narration_fade_out_secs: 3.0,
            sfx_fade_in_secs: 0.0,
            sfx_fade_out_secs: 0.0,
        }
    }
}

impl SoundGlobalSettings {
    // A kind's volume: its own master volume times the master volume.
    #[inline]
    fn master_volume(&self, kind: SoundKind) -> f32 {
        let volume = match kind {
            SoundKind::Sfx => self.sfx_master_volume,
            SoundKind::Ambience => self.ambience_master_volume,
            SoundKind::SpatialAmbience => self.spatial_master_volume,
            SoundKind::Music => self.music_master_volume,
            SoundKind::Narration => self.narration_master_volume,
        };
        volume * self.master_volume
    }

    #[inline]
    fn fade_in_secs(&self, kind: SoundKind) -> Seconds {
        match kind {
            SoundKind::Sfx => self.sfx_fade_in_secs,
            SoundKind::Ambience => self.ambience_fade_in_secs,
            SoundKind::SpatialAmbience => self.spatial_fade_in_secs,
            SoundKind::Music => self.music_fade_in_secs,
            SoundKind::Narration => self.narration_fade_in_secs,
        }
    }

    #[inline]
    fn fade_out_secs(&self, kind: SoundKind) -> Seconds {
        match kind {
            SoundKind::Sfx => self.sfx_fade_out_secs,
            SoundKind::Ambience => self.ambience_fade_out_secs,
            SoundKind::SpatialAmbience => self.spatial_fade_out_secs,
            SoundKind::Music => self.music_fade_out_secs,
            SoundKind::Narration => self.narration_fade_out_secs,
        }
    }
}

// ----------------------------------------------
// PlaySoundParams
// ----------------------------------------------

struct PlaySoundParams<'a, R>
where
    R: SoundAssetRegistry,
{
    registry: &'a R,
    settings: &'a SoundGlobalSettings,
    kind: SoundKind,
    key_hash: StringHash,
    position: IsoPointF32,
    looping: bool,
}

// ----------------------------------------------
// SoundSystemBackend / SoundAssetRegistry
// ----------------------------------------------

trait SoundSystemBackend: Sized {
    type Registry: SoundAssetRegistry;

    fn new() -> Option<Box<Self>>;
    fn update(&mut self, listener_position: IsoPointF32, settings: &SoundGlobalSettings);
    fn set_volumes(&mut self, settings: &SoundGlobalSettings);
    fn listener_position(&self) -> IsoPointF32;
    fn sounds_playing(&self) -> usize;

    fn play(&mut self, params: PlaySoundParams<Self::Registry>) -> SoundHandle;
    fn stop(&mut self, sound_handle: SoundHandle, settings: &SoundGlobalSettings);
    fn stop_kind(&mut self, kind: SoundKind, fade_out: Seconds);
    fn stop_all(&mut self, settings: &SoundGlobalSettings);
    fn is_playing(&self, sound_handle: SoundHandle) -> bool;
}

trait SoundAssetRegistry: Sized {
    fn new() -> Self;
    fn load_sfx(&mut self, path: PathRef) -> SfxSoundKey;
    fn load_ambience(&mut self, path: PathRef) -> AmbienceSoundKey;
    fn load_music(&mut self, path: PathRef) -> MusicSoundKey;
    fn load_narration(&mut self, path: PathRef) -> NarrationSoundKey;
    fn unload_all(&mut self);
    fn sounds_loaded(&self) -> usize;
    // A sound effect file's length, from its WAV header (None: not a WAV, or unreadable). Kept
    // once read. It doesn't need the sound loaded or an audio device.
    fn sfx_length(&mut self, path: PathRef) -> Option<Seconds>;
}

// ----------------------------------------------
// SoundSystem
// ----------------------------------------------

pub struct SoundSystem {
    backend: Option<Box<SoundSystemBackendImpl>>,
    registry: SoundAssetRegistryImpl,
    settings: SoundGlobalSettings,
}

impl SoundSystem {
    pub fn new(settings: SoundGlobalSettings) -> Self {
        let mut backend = SoundSystemBackendImpl::new();
        // The backends that keep the volumes on their tracks (Web Audio) start at them.
        if let Some(backend) = &mut backend {
            backend.set_volumes(&settings);
        }
        Self { backend, registry: SoundAssetRegistryImpl::new(), settings }
    }

    // A sound system that plays nothing and opens no audio device, as when the device fails to
    // start (--headless). Sound files' lengths are still read (sfx_length), so the UI's sound
    // roles keep their timing.
    pub fn silent(settings: SoundGlobalSettings) -> Self {
        Self { backend: None, registry: SoundAssetRegistryImpl::new(), settings }
    }

    #[inline]
    pub fn is_initialized(&self) -> bool {
        self.backend.is_some()
    }

    #[inline]
    pub fn current_sound_settings(&self) -> SoundGlobalSettings {
        self.settings
    }

    pub fn change_sound_settings(&mut self, settings: SoundGlobalSettings) {
        self.settings = settings;
        if let Some(backend) = &mut self.backend {
            backend.set_volumes(&self.settings);
        }
    }

    // ----------------------
    // Debug UI accessors:
    // ----------------------

    #[inline]
    pub(crate) fn listener_position(&self) -> Vec2 {
        self.backend.as_ref().map_or(Vec2::zero(), |backend| backend.listener_position().0)
    }

    #[inline]
    pub(crate) fn sounds_playing(&self) -> usize {
        self.backend.as_ref().map_or(0, |backend| backend.sounds_playing())
    }

    #[inline]
    pub(crate) fn sounds_loaded(&self) -> usize {
        self.registry.sounds_loaded()
    }

    // ----------------------
    // Per-frame update:
    // ----------------------

    pub fn update(&mut self, listener_position: IsoPointF32) {
        if let Some(backend) = &mut self.backend {
            backend.update(listener_position, &self.settings);
        }
        // Else if backend failed to initialize we'll operate as a no-op/null SoundSystem.
    }

    // ----------------------
    // Sound Loading:
    // ----------------------

    pub fn load_sfx(&mut self, path: PathRef) -> SfxSoundKey {
        if !self.is_initialized() {
            return SfxSoundKey::invalid();
        }
        self.registry.load_sfx(path)
    }

    pub fn load_ambience(&mut self, path: PathRef) -> AmbienceSoundKey {
        if !self.is_initialized() {
            return AmbienceSoundKey::invalid();
        }
        self.registry.load_ambience(path)
    }

    pub fn load_music(&mut self, path: PathRef) -> MusicSoundKey {
        if !self.is_initialized() {
            return MusicSoundKey::invalid();
        }
        self.registry.load_music(path)
    }

    pub fn load_narration(&mut self, path: PathRef) -> NarrationSoundKey {
        if !self.is_initialized() {
            return NarrationSoundKey::invalid();
        }
        self.registry.load_narration(path)
    }

    // Clears the sound registry. Note that any sound still playing is
    // not freed immediately, only after it finishes playing or is stopped.
    pub fn unload_all(&mut self) {
        self.registry.unload_all();
    }

    // ----------------------
    // Sound Play/Stop:
    // ----------------------

    pub fn play_sfx(&mut self, sound_key: SfxSoundKey, looping: bool) -> SoundHandle {
        self.play_backend(SoundKind::Sfx, sound_key.hash, IsoPointF32::default(), looping)
    }

    pub fn play_ambience(&mut self, sound_key: AmbienceSoundKey, looping: bool) -> SoundHandle {
        self.play_backend(SoundKind::Ambience, sound_key.hash, IsoPointF32::default(), looping)
    }

    pub fn play_spatial_ambience(
        &mut self,
        sound_key: AmbienceSoundKey,
        world_position: IsoPointF32,
        looping: bool,
    ) -> SoundHandle {
        self.play_backend(SoundKind::SpatialAmbience, sound_key.hash, world_position, looping)
    }

    pub fn play_music(&mut self, sound_key: MusicSoundKey, looping: bool) -> SoundHandle {
        self.play_backend(SoundKind::Music, sound_key.hash, IsoPointF32::default(), looping)
    }

    pub fn play_narration(&mut self, sound_key: NarrationSoundKey, looping: bool) -> SoundHandle {
        self.play_backend(SoundKind::Narration, sound_key.hash, IsoPointF32::default(), looping)
    }

    fn play_backend(&mut self, kind: SoundKind, key_hash: StringHash, position: IsoPointF32, looping: bool) -> SoundHandle {
        if let Some(backend) = &mut self.backend {
            return backend.play(PlaySoundParams {
                registry: &self.registry,
                settings: &self.settings,
                kind,
                key_hash,
                position,
                looping,
            });
        }
        SoundHandle::invalid(kind)
    }

    // Stop all sounds on these tracks.
    pub fn stop_sfx(&mut self) {
        if let Some(backend) = &mut self.backend {
            backend.stop_kind(SoundKind::Sfx, self.settings.fade_out_secs(SoundKind::Sfx));
        }
    }

    pub fn stop_ambience(&mut self) {
        if let Some(backend) = &mut self.backend {
            backend.stop_kind(SoundKind::Ambience, self.settings.fade_out_secs(SoundKind::Ambience));
        }
    }

    pub fn stop_spatial_ambience(&mut self) {
        if let Some(backend) = &mut self.backend {
            backend.stop_kind(SoundKind::SpatialAmbience, self.settings.fade_out_secs(SoundKind::SpatialAmbience));
        }
    }

    pub fn stop_music(&mut self) {
        if let Some(backend) = &mut self.backend {
            backend.stop_kind(SoundKind::Music, self.settings.fade_out_secs(SoundKind::Music));
        }
    }

    pub fn stop_narration(&mut self) {
        if let Some(backend) = &mut self.backend {
            backend.stop_kind(SoundKind::Narration, self.settings.fade_out_secs(SoundKind::Narration));
        }
    }

    // Stop specific sound by handle.
    pub fn stop(&mut self, sound_handle: SoundHandle) {
        if let Some(backend) = &mut self.backend {
            backend.stop(sound_handle, &self.settings);
        }
    }

    // Stops all currently playing sounds.
    pub fn stop_all(&mut self) {
        if let Some(backend) = &mut self.backend {
            backend.stop_all(&self.settings);
        }
    }

    // A sound effect file's length in seconds, read from its WAV header, with or without an audio
    // device (the UI sounds' exclusivity runs on it: ui::sound). None: not a WAV, or unreadable.
    pub fn sfx_length(&mut self, path: PathRef) -> Option<Seconds> {
        self.registry.sfx_length(path)
    }

    // True if the sound is advancing and producing audio output (Fading-in, Playing, Fading-out).
    // False if the sound is not advancing (Paused, Stopped).
    pub fn is_playing(&self, sound_handle: SoundHandle) -> bool {
        if !sound_handle.is_valid() {
            return false;
        }

        if let Some(backend) = &self.backend {
            return backend.is_playing(sound_handle);
        }

        false
    }
}

// ----------------------------------------------
// Utilities
// ----------------------------------------------

// The length of a WAV file's audio, in seconds, from its header: the `data` chunk's size over the
// `fmt ` chunk's byte rate. None if the bytes aren't a RIFF WAVE file with both chunks.
pub fn wav_length(bytes: &[u8]) -> Option<Seconds> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let read_u32 = |at: usize| bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));

    let mut byte_rate = None;
    let mut data_size = None;
    let mut at = 12;
    while at + 8 <= bytes.len() && (byte_rate.is_none() || data_size.is_none()) {
        let id = &bytes[at..at + 4];
        let size = read_u32(at + 4)? as usize;
        let body = at + 8;
        match id {
            b"fmt " => byte_rate = read_u32(body + 8),
            b"data" => data_size = Some(size),
            _ => {}
        }
        at = body.checked_add(size)?.checked_add(size & 1)?; // Chunks are padded to an even size.
    }

    let byte_rate = byte_rate.filter(|rate| *rate > 0)?;
    Some(data_size? as f32 / byte_rate as f32)
}

#[inline]
fn linear_to_decibels(mut volume: f32) -> f32 {
    volume = volume.clamp(0.0, 1.0);

    // If near zero -> treat as silent.
    if volume <= 0.0001 {
        return -60.0;
    }

    20.0 * volume.log10()
}

// ----------------------------------------------
// Unit Tests
// ----------------------------------------------

#[cfg(test)]
mod tests {
    use super::wav_length;

    // A PCM WAV header for `data_size` bytes at `byte_rate`, with an extra chunk before the data.
    fn wav(byte_rate: u32, data_size: u32, odd_chunk: bool) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&0u32.to_le_bytes()); // The size isn't read.
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"fmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM.
        bytes.extend_from_slice(&1u16.to_le_bytes()); // Mono.
        bytes.extend_from_slice(&44_100u32.to_le_bytes());
        bytes.extend_from_slice(&byte_rate.to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        if odd_chunk {
            bytes.extend_from_slice(b"LIST");
            bytes.extend_from_slice(&3u32.to_le_bytes());
            bytes.extend_from_slice(&[1, 2, 3, 0]); // Three bytes and the pad.
        }
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_size.to_le_bytes());
        bytes
    }

    #[test]
    fn reads_the_length_from_the_header() {
        // 44.1 kHz, 16-bit mono: 88,200 bytes a second.
        assert_eq!(wav_length(&wav(88_200, 2_205, false)), Some(0.025));
        assert_eq!(wav_length(&wav(88_200, 88_200, true)), Some(1.0), "past a padded chunk");
    }

    #[test]
    fn rejects_what_isnt_a_wav() {
        assert_eq!(wav_length(b"OggS\0\0\0\0\0\0\0\0"), None);
        assert_eq!(wav_length(&wav(0, 100, false)), None, "no byte rate");
        let mut no_data = wav(88_200, 100, false);
        no_data.truncate(no_data.len() - 8);
        assert_eq!(wav_length(&no_data), None, "no data chunk");
    }
}
