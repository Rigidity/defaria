# Making music for Defaria

Music accompanies a player who might spend an hour building in one
place. Listen to a whole track twice, with a break between plays. Can you
still hear a footstep or a machine start? Does the opening demand attention
every time it returns? Leave space for the player and for the world.

## Give the planet a sound

Read the planet's design notes. Pick a mood, a small family of instruments
and a sense of pace for that world. Other planets can sound very different.
For each region, choose one recognisable detail to carry from day into
night. Write a fresh melody for each. Change the register, distance or
spacing of the answers so the player can hear the time of day.

The first planet is gentle. Start with **Wickwood at Dusk**, the approved
soft mix in `assets/mods/defaria/sounds/music/glowing_meadow_night.ogg`.
Listen for the soft first notes, the pauses before the tune takes shape
and how the final notes fade. Leave the approved 142-second master as it is.

| Region | Day | Night |
|---|---|---|
| Glowing Meadow | Airy felt piano with occasional glass notes in the pauses | Wickwood's rounded bell tones and soft piano |
| Lush Forest | Warm piano with gently plucked nylon strings answering | Low, muffled keys with a distant reply |
| Ancient Valleys | Widely spaced piano and resonant mallet tones | Lingering overtones and isolated notes with almost no sense of metre |

## Request an original instrumental

Use Sound's `audiogen:generate-audio` skill. Describe the sound in your
own words. Avoid artist and song references, borrowed melodies, vocals,
percussion and environmental effects. The game supplies the ambience.
If Sound is unavailable, report that and wait for direction.

Here is the actual Glowing Meadow day request. Adapt the musical question,
instruments and phrasing for each new piece. Reusing a prompt gives a new
performance. Keep the WAV to reproduce a particular mix.

```json
{
  "seconds": 142,
  "caption": {
    "description": "Original very quiet instrumental game score for exploring a gentle alien planet. Glowing meadow, early morning light. Airy soft piano in the middle register with a few translucent glass droplets far behind. A lilting rising question with a long breath and a falling response in gentle luminous major harmony, around 53 bpm. Intimate, rounded attacks, very slow rubato, ample silence between phrases, warm clear stereo with long natural decays. Pianissimo throughout, no beat, drums, voice, choir or sound effects. A tiny beginning, gradual development without a climax, and a complete ending that dies away.",
    "genres": [
      "ambient",
      "minimalist chamber music"
    ],
    "instruments": [
      "felt piano",
      "glass harmonica"
    ],
    "keywords": [
      "peaceful",
      "spacious",
      "delicate",
      "instrumental"
    ]
  },
  "sections": [
    {
      "start": 0,
      "end": 26,
      "description": "Almost silence, a few widely spaced single piano notes with soft pedal resonance. Wait a breath longer before answering."
    },
    {
      "start": 26,
      "end": 99,
      "description": "A simple rounded melody lifts in little arcs. A delicate glass note here and there catches the last pitch as the piano pauses. A few warm, widely voiced sixths, never busy."
    },
    {
      "start": 99,
      "end": 130,
      "description": "The first question returns very softly with a different final turn, glass dissolves, piano settles alone."
    },
    {
      "start": 130,
      "end": 142,
      "description": "One last soft note rings out into silence. Let the entire reverb tail disappear."
    }
  ]
}
```

For the first planet, aim for about 140–150 seconds. Give the opening
roughly 25 seconds to emerge. Let the tune develop without building to
a climax. Thin the arrangement about 40 seconds from the end and allow
the last note about 12 seconds to die away. Adjust the section times to
the piece. Keep natural pauses in the performance.

## Keep the source and mix a copy

1. Save the original WAV and its matching private continuation file together,
   with the same stem, outside the game repository. Keep the request and
   exact mix settings there too. Keep task IDs and download links private.
2. Listen through the entire WAV. Check for an abrupt first note, unwanted
   voices or beats, clicks, a long accidental dropout or a cut-off tail.
   Compare the opening, busiest passage and ending with the approved mix at
   the same playback volume.
3. Shape individual phrases first. For the five new first-planet tracks we
   faded in over five seconds, softened prominent opening notes and faded
   out over ten seconds starting twelve seconds from the end. Preserve the
   decay if it needs longer. Avoid compressing away the quiet passages.
4. Measure the shaped copy and adjust its gain. The first planet's reference
   is **−31.4 LUFS integrated** before the game volume controls. Subtract
   the measured loudness from that target to get the gain in dB. For a
   shaped track at −27.8 LUFS, apply −3.6 dB. Recheck the result by ear
   and meter. The six encoded tracks measure −31.7 to −31.3 LUFS with
   true peaks below −13 dBTP.

For example, in a private session directory, these commands apply the
142-second meadow day envelope and measure the result. The first 22
seconds gradually shed an extra 6 dB of attenuation. The gain of 6.6 dB
is specific to this source. Measure with zero gain first for a new take.

```sh
ffmpeg -n -i meadow.wav -af "volume='pow(10,(6.6-6*clip((22-t)/22,0,1))/20)':eval=frame,afade=in:d=5,afade=out:st=130:d=10" -c:a pcm_s16le mix.wav
ffmpeg -hide_banner -nostats -i mix.wav -af ebur128=peak=true:framelog=verbose -f null -
ffmpeg -n -i mix.wav -c:a libmp3lame -q:a 2 listen.mp3
ffmpeg -n -i mix.wav -map_metadata -1 -c:a libvorbis -q:a 2 track.ogg
ffmpeg -hide_banner -nostats -xerror -i track.ogg -af ebur128=peak=true:framelog=verbose -f null -
```

Listen to the encoded track all the way through. Check its duration,
loudness, peak and tail against the mix. Keep listening copies outside
the mod. Always encode from the approved WAV.

## Put the track in the game

- Use a descriptive name under the mod's `sounds/music/`. Add the Ogg
  and matching JSON5 sound definition. The first planet uses stereo
  48 kHz Vorbis at quality 2 and sound volume `0.8`. Record the source
  and any licensing details in `sounds/CREDITS.md`. Check the 4 MiB file
  and 16 MiB mod transfer limits.
- Follow [Music in the mod format](modding.md#music). Use qualified
  biome IDs or local names from the planet's biome list, including any
  older terrain variants. Never match translated names or list positions.
  Day starts at 0.25 and night at 0.75 on the first planet.
- Play a track to completion across boundaries. The first planet waits
  20–60 seconds before its first track and 120–360 seconds between tracks.
  Set those pauses in the playlist. Keep the audio files free of padding.
- Run `cargo content-check`, the music and sound tests and a headless
  scenario with `time set noon`, `time set midnight`, `wait` and `sounds`.
  Headless counts starts but plays no audio. Verify the correct choices,
  silence, transitions and mute in tests. Leave the windowed playtest to
  the player, especially the balance against wind, caves and machines.
