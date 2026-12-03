use rusqlite::{Connection, OptionalExtension, params};

use super::{Result, Store, StoreError};
use crate::{
    appearance::{Appearance, GlassPalette, LyricsFont, LyricsTextSize, LyricsTypography},
    visual::{
        AudioProfile, AudioResponse, PatternSelection, QualityChoice, SurfaceAppearance,
        VisualFlags, VisualSettings,
    },
};

pub(super) const MIGRATION: &str = "CREATE TABLE appearance (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    shell TEXT NOT NULL CHECK (shell IN ('fluid-glass', 'classic')),
    glass_palette TEXT NOT NULL CHECK (glass_palette IN
        ('auto', 'solar', 'abyss', 'ultraviolet', 'monochrome'))
) STRICT;";

/// Extends the palette list and adds independent pattern, effect and quality
/// fields. The old row keeps its shell and palette; visual defaults are added.
pub(super) const VISUAL_MIGRATION: &str = "ALTER TABLE appearance RENAME TO appearance_old;
    CREATE TABLE appearance (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        shell TEXT NOT NULL CHECK (shell IN ('fluid-glass', 'classic')),
        glass_palette TEXT NOT NULL CHECK (glass_palette IN
            ('auto', 'solar', 'abyss', 'ultraviolet', 'monochrome',
             'ember', 'acid', 'glacier', 'rosewood')),
        pattern TEXT NOT NULL DEFAULT 'auto' CHECK (pattern IN
            ('auto', 'thermal-flow', 'fluted-glass', 'interference',
             'signal-distortion', 'optical-caustics', 'light-leak',
             'gem-smoke', 'swirl', 'liquid-metal')),
        pattern_intensity INTEGER NOT NULL DEFAULT 65
            CHECK (pattern_intensity BETWEEN 0 AND 100),
        pattern_speed INTEGER NOT NULL DEFAULT 35
            CHECK (pattern_speed BETWEEN 0 AND 100),
        effects INTEGER NOT NULL DEFAULT 127
            CHECK (effects BETWEEN 0 AND 127),
        quality TEXT NOT NULL DEFAULT 'auto' CHECK (quality IN
            ('auto', 'ultra', 'high', 'balanced', 'eco', 'static'))
    ) STRICT;
    INSERT INTO appearance
        (id, shell, glass_palette, pattern, pattern_intensity, pattern_speed, effects, quality)
    SELECT id, shell, glass_palette, 'auto', 65, 35, 127, 'auto' FROM appearance_old;
    DROP TABLE appearance_old;";

/// The shell column was removed once Fluid Glass became the only shell.
/// Existing profiles keep their palette and visual choices.
pub(super) const SHELL_REMOVAL_MIGRATION: &str = "ALTER TABLE appearance RENAME TO appearance_old;
    CREATE TABLE appearance (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        glass_palette TEXT NOT NULL CHECK (glass_palette IN
            ('auto', 'solar', 'abyss', 'ultraviolet', 'monochrome',
             'ember', 'acid', 'glacier', 'rosewood')),
        pattern TEXT NOT NULL DEFAULT 'auto' CHECK (pattern IN
            ('auto', 'thermal-flow', 'fluted-glass', 'interference',
             'signal-distortion', 'optical-caustics', 'light-leak',
             'gem-smoke', 'swirl', 'liquid-metal')),
        pattern_intensity INTEGER NOT NULL DEFAULT 65
            CHECK (pattern_intensity BETWEEN 0 AND 100),
        pattern_speed INTEGER NOT NULL DEFAULT 35
            CHECK (pattern_speed BETWEEN 0 AND 100),
        effects INTEGER NOT NULL DEFAULT 127
            CHECK (effects BETWEEN 0 AND 127),
        quality TEXT NOT NULL DEFAULT 'auto' CHECK (quality IN
            ('auto', 'ultra', 'high', 'balanced', 'eco', 'static')),
        audio_enabled INTEGER NOT NULL DEFAULT 1
            CHECK (audio_enabled IN (0, 1)),
        audio_profile TEXT NOT NULL DEFAULT 'balanced'
            CHECK (audio_profile IN ('calm', 'balanced', 'immersive')),
        audio_sensitivity INTEGER NOT NULL DEFAULT 65
            CHECK (audio_sensitivity BETWEEN 0 AND 100),
        audio_channels INTEGER NOT NULL DEFAULT 63
            CHECK (audio_channels BETWEEN 0 AND 63),
        surface_opacity INTEGER NOT NULL DEFAULT 50
            CHECK (surface_opacity BETWEEN 0 AND 100),
        surface_blur INTEGER NOT NULL DEFAULT 50
            CHECK (surface_blur BETWEEN 0 AND 100),
        neutral_background INTEGER NOT NULL DEFAULT 0
            CHECK (neutral_background IN (0, 1))
    ) STRICT;
    INSERT INTO appearance
        (id, glass_palette, pattern, pattern_intensity, pattern_speed, effects, quality,
         audio_enabled, audio_profile, audio_sensitivity, audio_channels,
         surface_opacity, surface_blur, neutral_background)
    SELECT id, glass_palette, pattern, pattern_intensity, pattern_speed, effects, quality,
           audio_enabled, audio_profile, audio_sensitivity, audio_channels,
           surface_opacity, surface_blur, neutral_background
    FROM appearance_old;
    DROP TABLE appearance_old;";

const COLUMNS: &str = "glass_palette, pattern, pattern_intensity, pattern_speed, effects, quality";
const AUDIO_COLUMNS: &str = "audio_enabled, audio_profile, audio_sensitivity, audio_channels";
const SURFACE_COLUMNS: &str = "surface_opacity, surface_blur, neutral_background";

pub(super) const AUDIO_RESPONSE_MIGRATION: &str = "
    ALTER TABLE appearance ADD COLUMN audio_enabled INTEGER NOT NULL DEFAULT 1
        CHECK (audio_enabled IN (0, 1));
    ALTER TABLE appearance ADD COLUMN audio_profile TEXT NOT NULL DEFAULT 'balanced'
        CHECK (audio_profile IN ('calm', 'balanced', 'immersive'));
    ALTER TABLE appearance ADD COLUMN audio_sensitivity INTEGER NOT NULL DEFAULT 65
        CHECK (audio_sensitivity BETWEEN 0 AND 100);
    ALTER TABLE appearance ADD COLUMN audio_channels INTEGER NOT NULL DEFAULT 63
        CHECK (audio_channels BETWEEN 0 AND 63);";

pub(super) const SURFACE_MIGRATION: &str = "
    ALTER TABLE appearance ADD COLUMN surface_opacity INTEGER NOT NULL DEFAULT 50
        CHECK (surface_opacity BETWEEN 0 AND 100);
    ALTER TABLE appearance ADD COLUMN surface_blur INTEGER NOT NULL DEFAULT 50
        CHECK (surface_blur BETWEEN 0 AND 100);
    ALTER TABLE appearance ADD COLUMN neutral_background INTEGER NOT NULL DEFAULT 0
        CHECK (neutral_background IN (0, 1));";

pub(super) const LYRICS_TYPOGRAPHY_MIGRATION: &str = "
    ALTER TABLE appearance ADD COLUMN lyrics_font TEXT NOT NULL DEFAULT 'default'
        CHECK (lyrics_font IN ('default', 'system-sans', 'serif'));
    ALTER TABLE appearance ADD COLUMN lyrics_size TEXT NOT NULL DEFAULT 'standard'
        CHECK (lyrics_size IN ('small', 'standard', 'large'));";

impl Store {
    pub(crate) fn appearance(&self) -> Result<Option<Appearance>> {
        let saved = self
            .connect()?
            .query_row(
                &format!(
                    "SELECT {COLUMNS}, {AUDIO_COLUMNS}, {SURFACE_COLUMNS}, lyrics_font, lyrics_size
                          FROM appearance WHERE id = 1"
                ),
                [],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, i64>(3)?,
                        row.get::<_, i64>(4)?,
                        row.get::<_, String>(5)?,
                        row.get::<_, bool>(6)?,
                        row.get::<_, String>(7)?,
                        row.get::<_, u8>(8)?,
                        row.get::<_, u8>(9)?,
                        SurfaceAppearance {
                            opacity: row.get(10)?,
                            blur: row.get(11)?,
                            neutral: row.get(12)?,
                        },
                        row.get::<_, String>(13)?,
                        row.get::<_, String>(14)?,
                    ))
                },
            )
            .optional()?;
        saved
            .map(
                |(
                    palette,
                    pattern,
                    intensity,
                    speed,
                    effects,
                    quality,
                    audio_enabled,
                    audio_profile,
                    sensitivity,
                    channels,
                    surface,
                    lyrics_font,
                    lyrics_size,
                )| {
                    Ok(Appearance {
                        palette: GlassPalette::parse(&palette).ok_or(StoreError::InvalidData)?,
                        lyrics: LyricsTypography {
                            font: LyricsFont::parse(&lyrics_font).ok_or(StoreError::InvalidData)?,
                            size: LyricsTextSize::parse(&lyrics_size)
                                .ok_or(StoreError::InvalidData)?,
                        },
                        visual: VisualSettings {
                            pattern: PatternSelection::parse(&pattern)
                                .ok_or(StoreError::InvalidData)?,
                            intensity: intensity.clamp(0, 100) as f32 / 100.0,
                            speed: speed.clamp(0, 100) as f32 / 100.0,
                            effects: VisualFlags::from_bits(effects.clamp(0, 127) as u8),
                            quality: QualityChoice::parse(&quality)
                                .ok_or(StoreError::InvalidData)?,
                            audio: AudioResponse::from_stored(
                                audio_enabled,
                                AudioProfile::parse(&audio_profile)
                                    .ok_or(StoreError::InvalidData)?,
                                sensitivity,
                                channels,
                            )
                            .ok_or(StoreError::InvalidData)?,
                            surface,
                        },
                    })
                },
            )
            .transpose()
    }

    #[cfg(test)]
    fn save_glass_palette(&self, palette: GlassPalette) -> Result<()> {
        Self::save_glass_palette_in(&self.connect()?, palette)
    }

    pub(super) fn save_glass_palette_in(
        connection: &Connection,
        palette: GlassPalette,
    ) -> Result<()> {
        connection.execute(
            &format!(
                "INSERT INTO appearance (id, {COLUMNS}) VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (id) DO UPDATE SET glass_palette = excluded.glass_palette"
            ),
            params![palette.as_str(), "auto", 65, 35, 127, "auto"],
        )?;
        Ok(())
    }

    #[cfg(test)]
    fn save_visual(&self, visual: VisualSettings, initial_palette: GlassPalette) -> Result<()> {
        Self::save_visual_in(&self.connect()?, visual, initial_palette)
    }

    pub(super) fn save_visual_in(
        connection: &Connection,
        visual: VisualSettings,
        initial_palette: GlassPalette,
    ) -> Result<()> {
        connection.execute(
            &format!(
                "INSERT INTO appearance (id, {COLUMNS}, {AUDIO_COLUMNS}, {SURFACE_COLUMNS})
                 VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                 ON CONFLICT (id) DO UPDATE SET
                     pattern = excluded.pattern,
                     pattern_intensity = excluded.pattern_intensity,
                     pattern_speed = excluded.pattern_speed,
                     effects = excluded.effects,
                     quality = excluded.quality,
                     audio_enabled = excluded.audio_enabled,
                     audio_profile = excluded.audio_profile,
                     audio_sensitivity = excluded.audio_sensitivity,
                     audio_channels = excluded.audio_channels,
                     surface_opacity = excluded.surface_opacity,
                     surface_blur = excluded.surface_blur,
                     neutral_background = excluded.neutral_background"
            ),
            params![
                initial_palette.as_str(),
                visual.pattern.as_str(),
                (visual.intensity.clamp(0., 1.) * 100.).round() as u8,
                (visual.speed.clamp(0., 1.) * 100.).round() as u8,
                visual.effects.bits(),
                visual.quality.as_str(),
                visual.audio.enabled,
                visual.audio.profile.as_str(),
                visual.audio.sensitivity(),
                visual.audio.channels(),
                visual.surface.opacity.min(100),
                visual.surface.blur.min(100),
                visual.surface.neutral,
            ],
        )?;
        Ok(())
    }

    pub(super) fn save_lyrics_typography_in(
        connection: &Connection,
        typography: LyricsTypography,
    ) -> Result<()> {
        connection.execute(
            "INSERT INTO appearance (id, glass_palette, lyrics_font, lyrics_size)
             VALUES (1, 'auto', ?1, ?2)
             ON CONFLICT (id) DO UPDATE SET
                 lyrics_font = excluded.lyrics_font,
                 lyrics_size = excluded.lyrics_size",
            params![typography.font.as_str(), typography.size.as_str()],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::visual::PatternId;

    fn visual(pattern: PatternSelection, quality: QualityChoice) -> VisualSettings {
        VisualSettings {
            pattern,
            intensity: 0.72,
            speed: 0.41,
            effects: VisualFlags::from_bits(VisualFlags::GRAIN | VisualFlags::BLOOM),
            quality,
            audio: AudioResponse::from_stored(false, AudioProfile::Immersive, 21, 42).unwrap(),
            surface: SurfaceAppearance {
                opacity: 75,
                blur: 32,
                neutral: true,
            },
        }
    }

    #[test]
    fn the_saved_appearance_survives_a_restart_and_fields_do_not_clobber() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        assert_eq!(store.appearance().unwrap(), None);
        store.save_glass_palette(GlassPalette::Rosewood).unwrap();
        let expected = Appearance {
            palette: GlassPalette::Rosewood,
            ..Appearance::default()
        };
        assert_eq!(
            Store::open(directory.path()).unwrap().appearance().unwrap(),
            Some(expected)
        );
        let chosen = Appearance {
            visual: visual(
                PatternSelection::Fixed(PatternId::LiquidMetal),
                QualityChoice::High,
            ),
            ..expected
        };
        store
            .save_visual(chosen.visual, GlassPalette::Auto)
            .unwrap();
        assert_eq!(
            Store::open(directory.path()).unwrap().appearance().unwrap(),
            Some(chosen)
        );
        let appearance = Appearance {
            lyrics: LyricsTypography {
                font: LyricsFont::Serif,
                size: LyricsTextSize::Large,
            },
            ..chosen
        };
        assert!(matches!(
            store
                .write_local_change(crate::storage::LocalChange::LyricsTypography(
                    appearance.lyrics,
                ))
                .unwrap(),
            crate::storage::LocalChangeState::Applied
        ));
        assert_eq!(
            Store::open(directory.path()).unwrap().appearance().unwrap(),
            Some(appearance)
        );
        store.save_glass_palette(GlassPalette::Auto).unwrap();
        store
            .save_visual(VisualSettings::default(), GlassPalette::Rosewood)
            .unwrap();
        assert_eq!(
            Store::open(directory.path()).unwrap().appearance().unwrap(),
            Some(Appearance {
                palette: GlassPalette::Auto,
                visual: VisualSettings::default(),
                ..appearance
            })
        );
    }

    #[test]
    fn the_legacy_shell_column_is_migrated_away_without_losing_the_profile() {
        let directory = tempfile::tempdir().unwrap();
        // A profile written before the shell removal: all earlier migrations
        // ran, and the row still carries the Classic choice.
        let shell_removal = crate::storage::MIGRATIONS
            .iter()
            .position(|migrations| migrations.contains(&SHELL_REMOVAL_MIGRATION))
            .expect("the shell removal migration is registered");
        let previous = Store::versioned_fixture(directory.path(), shell_removal).unwrap();
        previous
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO appearance (id, shell, glass_palette)
                 VALUES (1, 'classic', 'abyss')",
                [],
            )
            .unwrap();
        let migrated = Store::open(directory.path()).unwrap();
        let saved = migrated.appearance().unwrap().unwrap();
        assert_eq!(saved.palette, GlassPalette::Abyss);
        assert_eq!(saved.lyrics, LyricsTypography::default());
        let has_shell: bool = migrated
            .connect()
            .unwrap()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('appearance') WHERE name = 'shell')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!has_shell, "the legacy shell column must be gone");
    }

    #[test]
    fn an_unknown_stored_value_is_reported_as_damaged_data() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        store
            .connect()
            .unwrap()
            .execute_batch(
                "PRAGMA ignore_check_constraints = ON;
                 INSERT INTO appearance (id, glass_palette)
                 VALUES (1, 'unknown');",
            )
            .unwrap();
        assert!(matches!(store.appearance(), Err(StoreError::InvalidData)));
    }
}
