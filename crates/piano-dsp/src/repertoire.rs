//! Classical Repertoire & Polyphonic Waterfall Sequencer in Pure Rust
//! Includes 5 public-domain masterpieces:
//! 0: Prelude in C Major, BWV 846 — J.S. Bach
//! 1: Canon in D — Johann Pachelbel
//! 2: Für Elise, WoO 59 — Ludwig van Beethoven
//! 3: Clair de Lune — Claude Debussy
//! 4: Ode to Joy (Concert Arrangement) — Ludwig van Beethoven

#[derive(Clone, Copy, Debug)]
pub struct ScoreNote {
    pub start_beat: f32,
    pub dur_beats: f32,
    pub midi: u8,
    pub velocity: f32,
    pub right_hand: bool,
}

pub struct Song {
    pub id: usize,
    pub title: &'static str,
    pub composer: &'static str,
    pub default_bpm: f32,
    pub total_beats: f32,
    pub notes: Vec<ScoreNote>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum PlayMode {
    Stopped = 0,
    AutoConcert = 1,
    WaitForNote = 2,
}

impl PlayMode {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::AutoConcert,
            2 => Self::WaitForNote,
            _ => Self::Stopped,
        }
    }
}

pub fn build_repertoire() -> Vec<Song> {
    vec![
        build_bach_prelude_c(),
        build_canon_in_d(),
        build_fur_elise(),
        build_clair_de_lune(),
        build_ode_to_joy(),
    ]
}

fn n(start_beat: f32, dur_beats: f32, midi: u8, velocity: f32, right_hand: bool) -> ScoreNote {
    ScoreNote {
        start_beat,
        dur_beats,
        midi,
        velocity,
        right_hand,
    }
}

/// 0. J.S. Bach — Prelude in C Major, BWV 846 (Measures 1–12 + Resolution)
fn build_bach_prelude_c() -> Song {
    let chords: [[u8; 5]; 11] = [
        [60, 64, 67, 72, 76], // C
        [60, 62, 69, 74, 77], // Dm7/C
        [59, 62, 67, 74, 77], // G7/B
        [60, 64, 67, 72, 76], // C
        [60, 64, 69, 76, 81], // Am/C
        [60, 62, 66, 69, 74], // D7/C
        [59, 62, 67, 74, 79], // G/B
        [59, 60, 64, 67, 72], // Cmaj7/B
        [57, 60, 64, 67, 72], // Am7
        [50, 57, 62, 66, 72], // D7
        [55, 59, 62, 67, 71], // G
    ];

    let mut notes = Vec::new();
    let mut beat = 0.0_f32;

    for chord in &chords {
        // Each measure repeats the 8-sixteenth-note broken figure twice (4 beats)
        for _half in 0..2 {
            // Bass & tenor sustain across the 2-beat half-bar
            notes.push(n(beat, 1.95, chord[0], 0.68, false));
            notes.push(n(beat + 0.25, 1.70, chord[1], 0.62, false));
            let pattern = [chord[2], chord[3], chord[4], chord[2], chord[3], chord[4]];
            for (i, &pitch) in pattern.iter().enumerate() {
                let vel = if i == 2 || i == 5 { 0.74 } else { 0.63 };
                notes.push(n(beat + 0.5 + (i as f32) * 0.25, 0.24, pitch, vel, true));
            }
            beat += 2.0;
        }
    }

    // Final C Major resolution chord
    for &(m, rh) in &[
        (48, false),
        (55, false),
        (60, false),
        (64, true),
        (67, true),
        (72, true),
    ] {
        notes.push(n(beat, 3.6, m, 0.75, rh));
    }
    beat += 4.0;

    Song {
        id: 0,
        title: "巴赫 C大调前奏曲 · BWV 846",
        composer: "J.S. Bach",
        default_bpm: 76.0,
        total_beats: beat,
        notes,
    }
}

/// 1. Johann Pachelbel — Canon in D (Theme & Flowing Variation)
fn build_canon_in_d() -> Song {
    let bass_cycle: [(u8, u8, u8); 8] = [
        (50, 57, 62), // D
        (45, 52, 57), // A
        (47, 54, 59), // Bm
        (42, 49, 54), // F#m
        (43, 50, 55), // G
        (38, 45, 50), // D
        (43, 50, 55), // G
        (45, 52, 57), // A
    ];

    let mut notes = Vec::new();
    let mut b = 0.0_f32;

    // Cycle 1: Lyrical Theme
    let theme1: [u8; 8] = [78, 76, 74, 73, 71, 69, 71, 73];
    for i in 0..8 {
        let (b0, b1, b2) = bass_cycle[i];
        notes.push(n(b, 1.9, b0, 0.68, false));
        notes.push(n(b + 0.5, 1.4, b1, 0.58, false));
        notes.push(n(b + 1.0, 0.95, b2, 0.60, false));
        notes.push(n(b, 1.92, theme1[i], 0.80, true));
        b += 2.0;
    }

    // Cycle 2: Flowing Eighth-Note Variation
    let var_melody: [[u8; 4]; 8] = [
        [74, 78, 81, 79],
        [78, 74, 78, 76],
        [74, 71, 74, 81],
        [79, 83, 81, 79],
        [78, 74, 76, 73],
        [74, 78, 81, 69],
        [71, 79, 78, 76],
        [76, 74, 73, 76],
    ];

    for i in 0..8 {
        let (b0, b1, b2) = bass_cycle[i];
        notes.push(n(b, 1.9, b0, 0.68, false));
        notes.push(n(b + 0.5, 0.5, b1, 0.56, false));
        notes.push(n(b + 1.0, 0.5, b2, 0.58, false));
        notes.push(n(b + 1.5, 0.5, b1, 0.54, false));

        for (k, &m) in var_melody[i].iter().enumerate() {
            notes.push(n(b + (k as f32) * 0.5, 0.48, m, 0.78, true));
        }
        b += 2.0;
    }

    // Warm D Major Finale
    for &(m, rh) in &[(50, false), (57, false), (62, false), (66, true), (74, true)] {
        notes.push(n(b, 3.5, m, 0.78, rh));
    }
    b += 4.0;

    Song {
        id: 1,
        title: "D大调卡农 · Canon in D",
        composer: "Johann Pachelbel",
        default_bpm: 68.0,
        total_beats: b,
        notes,
    }
}

fn push_seq(notes: &mut Vec<ScoreNote>, t: &mut f32, seq: &[(u8, f32, bool, f32)]) {
    for &(m, dur, rh, vel) in seq {
        notes.push(n(*t, dur * 0.95, m, vel, rh));
        *t += dur;
    }
}

/// 2. Ludwig van Beethoven — Für Elise, WoO 59 (A-Section Theme)
fn build_fur_elise() -> Song {
    let mut notes = Vec::new();
    // 16th note = 0.5 beat at 114 BPM quarter pulse
    let s = 0.5_f32;
    let mut t = 0.0_f32;

    for pass in 0..2 {
        // Pickup: E5 D#5
        push_seq(&mut notes, &mut t, &[(76, s, true, 0.74), (75, s, true, 0.70)]);
        // Bar 1: E5 D#5 E5 B4 D5 C5
        push_seq(
            &mut notes,
            &mut t,
            &[
                (76, s, true, 0.76),
                (75, s, true, 0.70),
                (76, s, true, 0.78),
                (71, s, true, 0.72),
                (74, s, true, 0.76),
                (72, s, true, 0.72),
            ],
        );
        // Bar 2 (Am): A4 + LH A2 E3 A3 + RH C4 E4 A4
        notes.push(n(t, 1.4, 69, 0.78, true));
        notes.push(n(t, 2.6, 45, 0.66, false));
        notes.push(n(t + s, 2.1, 52, 0.58, false));
        notes.push(n(t + 2.0 * s, 1.6, 57, 0.60, false));
        t += 3.0 * s;
        push_seq(
            &mut notes,
            &mut t,
            &[
                (60, s, true, 0.66),
                (64, s, true, 0.70),
                (69, s, true, 0.74),
            ],
        );

        // Bar 3 (E Major): B4 + LH E2 E3 G#3
        notes.push(n(t, 1.4, 71, 0.78, true));
        notes.push(n(t, 2.6, 40, 0.66, false));
        notes.push(n(t + s, 2.1, 52, 0.58, false));
        notes.push(n(t + 2.0 * s, 1.6, 56, 0.60, false));
        t += 3.0 * s;

        if pass == 0 {
            push_seq(
                &mut notes,
                &mut t,
                &[
                    (64, s, true, 0.66),
                    (68, s, true, 0.70),
                    (71, s, true, 0.75),
                ],
            );
            // Bar 4 (Am): C5 + LH A2 E3 A3 + pickup E4
            notes.push(n(t, 1.4, 72, 0.80, true));
            notes.push(n(t, 2.6, 45, 0.66, false));
            notes.push(n(t + s, 2.1, 52, 0.58, false));
            notes.push(n(t + 2.0 * s, 1.6, 57, 0.60, false));
            t += 3.0 * s;
            push_seq(&mut notes, &mut t, &[(64, s, true, 0.65)]);
        } else {
            push_seq(
                &mut notes,
                &mut t,
                &[
                    (64, s, true, 0.66),
                    (72, s, true, 0.76),
                    (71, s, true, 0.74),
                ],
            );
            // Final Am cadence
            notes.push(n(t, 2.8, 69, 0.82, true));
            notes.push(n(t, 2.8, 45, 0.68, false));
            notes.push(n(t + s, 2.3, 52, 0.60, false));
            notes.push(n(t + 2.0 * s, 1.8, 57, 0.62, false));
            t += 6.0 * s;
        }
    }

    Song {
        id: 2,
        title: "致爱丽丝 · Für Elise",
        composer: "Ludwig van Beethoven",
        default_bpm: 112.0,
        total_beats: t,
        notes,
    }
}

/// 3. Claude Debussy — Clair de Lune (Opening Impressionist Reverie in Db Major)
fn build_clair_de_lune() -> Song {
    let mut notes = Vec::new();
    // Db Major: Db(49/61/73), Eb(63/75), F(65/77), Gb(66/78), Ab(56/68/80), Bb(70/82), C(72/84)
    // Bar 1 (9/8 = 3 dotted-quarter beats of 1.5 each -> 4.5 beats/bar)
    notes.push(n(0.0, 4.3, 65, 0.52, false)); // F4
    notes.push(n(0.0, 4.3, 68, 0.54, false)); // Ab4

    notes.push(n(1.0, 2.0, 77, 0.68, true)); // F5
    notes.push(n(1.0, 2.0, 80, 0.72, true)); // Ab5
    notes.push(n(3.0, 1.5, 73, 0.64, true)); // Db5
    notes.push(n(3.0, 1.5, 77, 0.68, true)); // F5

    // Bar 2
    notes.push(n(4.5, 4.3, 63, 0.50, false)); // Eb4
    notes.push(n(4.5, 4.3, 66, 0.52, false)); // Gb4
    notes.push(n(4.5, 0.75, 75, 0.66, true)); // Eb5
    notes.push(n(5.25, 0.75, 77, 0.70, true)); // F5
    notes.push(n(6.0, 2.8, 73, 0.65, true)); // Db5

    // Bar 3
    notes.push(n(9.0, 4.3, 61, 0.50, false)); // Db4
    notes.push(n(9.0, 4.3, 65, 0.52, false)); // F4
    notes.push(n(10.0, 0.75, 72, 0.63, true)); // C5
    notes.push(n(10.75, 0.75, 73, 0.67, true)); // Db5
    notes.push(n(11.5, 2.8, 70, 0.64, true)); // Bb4

    // Bar 4-5: Deep Db bass pedal & descending moonlit sixths
    notes.push(n(13.5, 4.4, 49, 0.62, false)); // Db3
    notes.push(n(13.5, 4.4, 56, 0.58, false)); // Ab3
    notes.push(n(14.5, 1.5, 68, 0.62, true)); // Ab4
    notes.push(n(14.5, 1.5, 73, 0.68, true)); // Db5
    notes.push(n(16.0, 1.0, 66, 0.58, true)); // Gb4
    notes.push(n(16.0, 1.0, 70, 0.64, true)); // Bb4
    notes.push(n(17.0, 1.0, 65, 0.58, true)); // F4
    notes.push(n(17.0, 1.0, 68, 0.64, true)); // Ab4

    // Bar 6: Lush Db Major 9 shimmer chord
    for &(m, rh, delay) in &[
        (49, false, 0.0),
        (56, false, 0.12),
        (61, false, 0.24),
        (65, true, 0.36),
        (68, true, 0.48),
        (75, true, 0.60),
        (77, true, 0.72),
    ] {
        notes.push(n(18.0 + delay, 4.2 - delay, m, 0.64, rh));
    }

    Song {
        id: 3,
        title: "月光曲 · Clair de Lune",
        composer: "Claude Debussy",
        default_bpm: 64.0,
        total_beats: 22.5,
        notes,
    }
}

/// 4. Ludwig van Beethoven — Ode to Joy (Beginner-Friendly White-Key Concert Arrangement)
fn build_ode_to_joy() -> Song {
    let mut notes = Vec::new();
    // Melody phrases (midi, start, dur)
    let melody: &[(u8, f32, f32)] = &[
        // Phrase 1
        (64, 0.0, 1.0),
        (64, 1.0, 1.0),
        (65, 2.0, 1.0),
        (67, 3.0, 1.0),
        (67, 4.0, 1.0),
        (65, 5.0, 1.0),
        (64, 6.0, 1.0),
        (62, 7.0, 1.0),
        (60, 8.0, 1.0),
        (60, 9.0, 1.0),
        (62, 10.0, 1.0),
        (64, 11.0, 1.0),
        (64, 12.0, 1.5),
        (62, 13.5, 0.5),
        (62, 14.0, 2.0),
        // Phrase 2
        (64, 16.0, 1.0),
        (64, 17.0, 1.0),
        (65, 18.0, 1.0),
        (67, 19.0, 1.0),
        (67, 20.0, 1.0),
        (65, 21.0, 1.0),
        (64, 22.0, 1.0),
        (62, 23.0, 1.0),
        (60, 24.0, 1.0),
        (60, 25.0, 1.0),
        (62, 26.0, 1.0),
        (64, 27.0, 1.0),
        (62, 28.0, 1.5),
        (60, 29.5, 0.5),
        (60, 30.0, 2.0),
    ];

    for &(m, st, d) in melody {
        notes.push(n(st, d * 0.94, m, 0.80, true));
    }

    // Left-hand warm accompaniment dyads every 2 beats
    let lh_chords: &[(f32, u8, u8)] = &[
        (0.0, 48, 55),  // C
        (2.0, 48, 57),  // F/C
        (4.0, 55, 59),  // G
        (6.0, 55, 59),  // G
        (8.0, 48, 55),  // C
        (10.0, 45, 52), // Am
        (12.0, 50, 57), // Dm
        (14.0, 43, 55), // G
        (16.0, 48, 55), // C
        (18.0, 48, 57), // F/C
        (20.0, 55, 59), // G
        (22.0, 52, 55), // Em
        (24.0, 45, 52), // Am
        (26.0, 53, 57), // F
        (28.0, 43, 55), // G
        (30.0, 48, 55), // C
    ];

    for &(st, m1, m2) in lh_chords {
        notes.push(n(st, 1.88, m1, 0.65, false));
        notes.push(n(st, 1.88, m2, 0.60, false));
    }

    notes.sort_by(|a, b| a.start_beat.partial_cmp(&b.start_beat).unwrap());

    Song {
        id: 4,
        title: "欢乐颂 · Ode to Joy",
        composer: "Ludwig van Beethoven",
        default_bpm: 110.0,
        total_beats: 32.0,
        notes,
    }
}

/// Serialize a song's full note list & metadata to compact JSON for Waterfall Canvas visualization
pub fn song_to_json(song: &Song) -> String {
    let mut out = String::with_capacity(song.notes.len() * 44 + 160);
    out.push_str(&format!(
        "{{\"id\":{},\"title\":\"{}\",\"composer\":\"{}\",\"bpm\":{:.1},\"totalBeats\":{:.2},\"notes\":[",
        song.id, song.title, song.composer, song.default_bpm, song.total_beats
    ));
    for (idx, note) in song.notes.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "[{:.3},{:.3},{},{:.2},{}]",
            note.start_beat,
            note.dur_beats,
            note.midi,
            note.velocity,
            if note.right_hand { 1 } else { 0 }
        ));
    }
    out.push_str("]}");
    out
}

pub fn repertoire_summary_json(songs: &[Song]) -> String {
    let mut out = String::from("[");
    for (i, s) in songs.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "{{\"id\":{},\"title\":\"{}\",\"composer\":\"{}\",\"bpm\":{:.1},\"totalBeats\":{:.2}}}",
            s.id, s.title, s.composer, s.default_bpm, s.total_beats
        ));
    }
    out.push(']');
    out
}
