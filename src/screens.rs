//! Application screens and the logic that chooses which one to show.
//!
//! [`select_screen`] is a pure decision function so it can be tested on the
//! host; [`draw_screen`] renders the chosen screen into a frame buffer.

use crate::electricity::Forecast;
use crate::kata::{IMAGES, LABELS, LOGO};
use crate::layout::{self, presets};
use crate::text::{TextAlignment, TextConfig, TextRenderer};
use crate::training::{Error as TrainingError, Record};
use alloc::format;
use alloc::string::String;
use chrono::{DateTime, Timelike, Utc};
use chrono_tz::Europe::Helsinki;
use crowpanel_ssd1680::{Display2in9, DisplayError};
use embedded_graphics::{
    image::Image, mono_font::iso_8859_15::FONT_7X13, pixelcolor::BinaryColor, prelude::*,
    primitives::Rectangle,
};

/// The content the display should show.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Screen<'a> {
    /// The clock has not been set yet.
    SetTime,
    /// The training workflow is paused by an error.
    TrainingError(TrainingError),
    /// A kata is selected for the current day.
    Reminder {
        /// Time of the redraw.
        now: DateTime<Utc>,
        /// The active day's record.
        record: &'a Record,
        /// Quarter-hour prices, if known.
        price: Option<&'a Forecast>,
    },
    /// Outside active hours.
    Rest,
}

/// Choose the screen for the current application state.
///
/// `now` is `None` while the clock is not trusted.
pub fn select_screen<'a>(
    now: Option<DateTime<Utc>>,
    training_error: Option<TrainingError>,
    active: Option<&'a Record>,
    price: Option<&'a Forecast>,
) -> Screen<'a> {
    match (now, training_error, active) {
        (None, _, _) => Screen::SetTime,
        (Some(_), Some(error), _) => Screen::TrainingError(error),
        (Some(now), None, Some(record)) => Screen::Reminder { now, record, price },
        (Some(_), None, None) => Screen::Rest,
    }
}

/// Short, user-facing description of a training error.
pub fn training_error_message(error: TrainingError) -> &'static str {
    match error {
        TrainingError::QueueFull => "Queue full: LIST / ACK",
        TrainingError::ClockWentBackwards => "Clock moved backwards",
        _ => "Training error: see serial",
    }
}

/// Helsinki-local `YYYY-MM-DD` date and `HH:MM` time strings for `now`.
pub fn helsinki_date_and_time(now: DateTime<Utc>) -> (String, String) {
    let local = now.with_timezone(&Helsinki);
    (
        format!("{}", local.date_naive()),
        format!("{:02}:{:02}", local.hour(), local.minute()),
    )
}

/// Clear the buffer and draw `screen`.
pub fn draw_screen(display: &mut Display2in9, screen: &Screen<'_>) -> Result<(), DisplayError> {
    layout::clear(display)?;
    match screen {
        Screen::SetTime => layout::draw_centered_message(display, "Set time via serial"),
        Screen::TrainingError(error) => {
            layout::draw_centered_message(display, training_error_message(*error))
        }
        Screen::Reminder { now, record, price } => {
            let (date, time) = helsinki_date_and_time(*now);
            let status = if record.confirmed_at.is_some() {
                "Completed"
            } else {
                "Press confirm"
            };
            draw_kata_reminder(display, &date, &time, &record.kata, status, *price)
        }
        Screen::Rest => layout::draw_centered_message(display, "Rest until 07:00"),
    }
}

/// Draw the daily kata reminder onto a cleared landscape buffer.
pub fn draw_kata_reminder(
    display: &mut Display2in9,
    date: &str,
    time: &str,
    kata_name: &str,
    status: &str,
    forecast: Option<&Forecast>,
) -> Result<(), DisplayError> {
    let illustration = IMAGES
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(kata_name))
        .map_or(&LOGO, |(_, image)| image);
    Image::new(illustration, Point::new(1, 1)).draw(display)?;
    let label = LABELS
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(kata_name));
    let kata_name = if let Some((canonical, bitmap)) = label {
        Image::with_center(bitmap, Point::new(195, 34)).draw(display)?;
        *canonical
    } else {
        kata_name
    };
    let length = kata_name.chars().count();
    let style = match length {
        0..=19 => presets::large_centered(),
        20..=28 => TextConfig::new(&FONT_7X13).alignment(TextAlignment::Center),
        _ => presets::centered(),
    };
    let baseline = if label.is_some() { 85 } else { 48 };
    if length > 39 {
        // Legacy names can be a single word of up to 64 bytes.
        let split = kata_name.char_indices().nth(39).unwrap().0;
        let (first, second) = kata_name.split_at(split);
        TextRenderer::write_line(display, first, 96, baseline - 6, style.clone())?;
        TextRenderer::write_line(display, second, 96, baseline + 3, style)?;
    } else {
        TextRenderer::write_text(display, kata_name, 96, baseline, 198, style)?;
    }
    TextRenderer::write_line(
        display,
        &format!("{date} {time}    {status}"),
        2,
        99,
        presets::body(),
    )?;
    TextRenderer::write_line(display, "c/kWh", 0, 99, presets::status())?;
    draw_prices(display, forecast)
}

fn draw_prices(display: &mut Display2in9, forecast: Option<&Forecast>) -> Result<(), DisplayError> {
    let Some((window, max)) = forecast.and_then(|w| w.ceiling().map(|max| (w, max))) else {
        return TextRenderer::write_line(
            display,
            "Prices unavailable",
            0,
            117,
            presets::centered(),
        );
    };
    let top = format!("{max}");
    for x in [0, 268] {
        TextRenderer::write_text(display, &top, x, 108, 28, presets::centered())?;
        TextRenderer::write_text(display, "0", x, 126, 28, presets::centered())?;
    }
    for (index, price) in window.slots.iter().enumerate() {
        let x = 28 + index as i32 * 5;
        let bar = match price {
            // A short floating dash distinguishes unknown prices from zero.
            None => Rectangle::new(Point::new(x, 114), Size::new(4, 1)),
            Some(n) if *n <= 0 => continue,
            Some(n) => {
                let scale = max as u32 * 1000;
                let height = ((*n as u32 * 26 + scale / 2) / scale).max(1);
                Rectangle::new(Point::new(x, 128 - height as i32), Size::new(4, height))
            }
        };
        display.fill_solid(&bar, BinaryColor::On)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;
    use chrono::{NaiveDate, TimeZone};
    use crowpanel_ssd1680::Display;
    use embedded_graphics::{pixelcolor::BinaryColor, prelude::DrawTarget};

    fn render(draw: impl FnOnce(&mut Display2in9) -> Result<(), DisplayError>) -> Vec<u8> {
        let mut display = layout::landscape();
        draw(&mut display).unwrap();
        display.buffer().to_vec()
    }

    fn record(confirmed: bool) -> Record {
        Record {
            date: NaiveDate::from_ymd_opt(2026, 11, 20).unwrap(),
            kata: "Bassai".try_into().unwrap(),
            confirmed_at: confirmed.then(|| Utc.with_ymd_and_hms(2026, 11, 20, 8, 0, 0).unwrap()),
        }
    }

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 20, 4, 5, 0).unwrap()
    }

    fn forecast() -> Forecast {
        crate::electricity::parse_forecast(
            r#"{"prices":[{"startDate":"2026-11-20T04:00:00Z","price":12}]}"#,
            now(),
        )
        .unwrap()
    }

    #[test]
    fn bilingual_artwork_stays_above_status_and_beside_illustration() {
        let draw = |name: &str| {
            render(|d| draw_kata_reminder(d, "2026-11-20", "06:05", name, "Completed", None))
        };
        let reference = draw("");
        for (name, image) in LABELS {
            assert!(image.size().width <= 196 && image.size().height <= 64);
            let frame = draw(name);
            assert_eq!(frame, draw(&name.to_ascii_lowercase()));
            let mut has_label = false;
            let mut has_romaji = false;
            for x in 91..296 {
                for y in 0..128 {
                    let offset = (295 - x) * 16 + y / 8;
                    if (frame[offset] ^ reference[offset]) & (0x80 >> (y % 8)) != 0 {
                        assert!((96..294).contains(&x) && y < 92, "{name}: {x},{y}");
                        has_label |= y < 68;
                        has_romaji |= y >= 68;
                    }
                }
            }
            assert!(has_label && has_romaji, "{name}");
        }
    }

    #[test]
    fn reminder_draws_matching_image_or_logo_in_the_left_square() {
        let check = |name: &str, image: &embedded_graphics::image::ImageRaw<'_, BinaryColor>| {
            let frame = render(|d| draw_kata_reminder(d, "", "", name, "", None));
            let expected = render(|d| Image::new(image, Point::new(1, 1)).draw(d));
            for x in 0..96 {
                let offset = (295 - x) * 16;
                assert_eq!(
                    &frame[offset..offset + 11],
                    &expected[offset..offset + 11],
                    "{name}"
                );
                assert_eq!(
                    frame[offset + 11] & 0xf0,
                    expected[offset + 11] & 0xf0,
                    "{name}"
                );
            }
        };
        check("unknown kata", &LOGO);
        for (name, image) in IMAGES {
            assert_eq!(image.size(), Size::new(90, 90));
            check(&name.to_ascii_lowercase(), image);
        }
    }

    #[test]
    fn long_legacy_name_wraps_without_overwriting_logo_or_status() {
        let draw = |name: &str| {
            render(|d| draw_kata_reminder(d, "2026-11-20", "06:05", name, "Completed", None))
        };
        let blank = draw("");
        let name = "A".repeat(38) + "é" + &"B".repeat(24);
        let frame = draw(&name);
        let mut rows = [false; 128];
        for x in 0..296 {
            for (y, changed) in rows.iter_mut().enumerate() {
                let offset = (295 - x) * 16 + y / 8;
                if (frame[offset] ^ blank[offset]) & (0x80 >> (y % 8)) != 0 {
                    assert!(x >= 96 && y < 92);
                    *changed = true;
                }
            }
        }
        assert!(rows[..45].contains(&true));
        assert!(rows[45..].contains(&true));
    }

    #[test]
    fn chart_has_uniform_bars_gaps_and_mirrored_labels() {
        let mut window = forecast();
        window.slots.fill(Some(12000));
        let buffer = render(|d| draw_prices(d, Some(&window)));
        // Rotate270 maps logical (x, y) to native (y, 295-x).
        let ink = |x: usize, y: usize| buffer[(295 - x) * 16 + y / 8] & (0x80 >> (y % 8)) == 0;
        for y in 102..128 {
            for x in 28..268 {
                assert_eq!(ink(x, y), (x - 28) % 5 < 4);
                assert!(!ink(x, 101));
            }
            for x in 0..28 {
                assert_eq!(ink(x, y), ink(x + 268, y));
            }
        }
        assert!((0..28).any(|x| (102..110).any(|y| ink(x, y))));
        assert!((0..28).any(|x| (120..128).any(|y| ink(x, y))));
    }

    #[test]
    fn missing_and_nonpositive_slots_are_distinct() {
        let mut window = forecast();
        window.slots[0] = Some(-1000);
        window.slots[1] = Some(0);
        assert_eq!(window.ceiling(), Some(1));
        let buffer = render(|d| draw_prices(d, Some(&window)));
        for x in 28..42 {
            assert_eq!(buffer[(295 - x) * 16 + 14] != 0xff, x >= 38);
        }
    }

    #[test]
    fn select_screen_prioritises_clock_then_error_then_record() {
        let record = record(false);
        let prices = forecast();
        let error = Some(TrainingError::QueueFull);
        assert_eq!(
            select_screen(None, error, Some(&record), None),
            Screen::SetTime
        );
        assert_eq!(
            select_screen(Some(now()), error, Some(&record), None),
            Screen::TrainingError(TrainingError::QueueFull)
        );
        assert_eq!(
            select_screen(Some(now()), None, Some(&record), Some(&prices)),
            Screen::Reminder {
                now: now(),
                record: &record,
                price: Some(&prices)
            }
        );
        assert_eq!(select_screen(Some(now()), None, None, None), Screen::Rest);
    }

    #[test]
    fn training_errors_have_actionable_messages() {
        assert_eq!(
            training_error_message(TrainingError::QueueFull),
            "Queue full: LIST / ACK"
        );
        assert_eq!(
            training_error_message(TrainingError::ClockWentBackwards),
            "Clock moved backwards"
        );
        assert_eq!(
            training_error_message(TrainingError::InvalidSchedule),
            "Training error: see serial"
        );
    }

    #[test]
    fn helsinki_time_is_formatted_locally() {
        let (date, time) =
            helsinki_date_and_time(Utc.with_ymd_and_hms(2026, 11, 20, 22, 7, 0).unwrap());
        assert_eq!(date, "2026-11-21");
        assert_eq!(time, "00:07");
    }

    #[test]
    fn reminder_shows_status_and_optional_price() {
        let unconfirmed = record(false);
        let confirmed = record(true);
        let reminder = |record, price| Screen::Reminder {
            now: now(),
            record,
            price,
        };
        let plain = render(|d| draw_screen(d, &reminder(&unconfirmed, None)));
        let completed = render(|d| draw_screen(d, &reminder(&confirmed, None)));
        let prices = forecast();
        let priced = render(|d| draw_screen(d, &reminder(&unconfirmed, Some(&prices))));

        assert_ne!(plain, render(layout::clear));
        assert_ne!(completed, plain);
        assert_ne!(priced, plain);
    }

    #[test]
    fn screens_replace_previous_content() {
        let record = record(false);
        let screens = [
            Screen::SetTime,
            Screen::TrainingError(TrainingError::ClockWentBackwards),
            Screen::Reminder {
                now: now(),
                record: &record,
                price: None,
            },
            Screen::Rest,
        ];
        for screen in &screens {
            let fresh = render(|d| draw_screen(d, screen));
            let redrawn = render(|d| {
                d.clear(BinaryColor::On)?;
                draw_screen(d, screen)
            });
            assert_eq!(redrawn, fresh);
        }
    }
}
