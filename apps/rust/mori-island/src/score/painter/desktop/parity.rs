//! Synthetic voices and timings used by the pre-migration lyric demo.
use super::*;
use crate::desktop::{Place, Position, Track};
use std::io::Write;
use windows::Win32::System::WinRT::*;

fn spans_at(text: &str, times: &[i32]) -> String {
    assert_eq!(text.chars().count() + 1, times.len());
    text.chars()
        .zip(times.windows(2))
        .map(|(c, ab)| format!(r#"<span begin="{}ms" end="{}ms">{c}</span>"#, ab[0], ab[1]))
        .collect()
}

fn draw(song: &Lyrics, place: &Place, name: &str) {
    let source = &song.p.output;
    let (w, h) = (source.w as usize, source.h as usize);
    let x = (place.x - source.w / 2) as usize;
    let y = (place.y - source.h / 2 + song.p.offset) as usize;
    assert!(w > 0 && h > 0 && x + w <= 1280 && y + h <= 640);
    assert!(source.pixels().iter().any(|v| v >> 24 > 80));
    let Some(path) = std::env::var_os("MORI_LYRIC_SCENE") else {
        return;
    };
    let Some(dir) = std::env::var_os("MORI_DESKTOP_TEST_FRAMES") else {
        return;
    };
    let mut sky = std::fs::read(path).unwrap();
    assert_eq!(sky.len(), 1280 * 640 * 4);
    for (n, ink) in source.pixels().iter().enumerate() {
        let bytes = ink.to_le_bytes();
        if bytes[3] == 0 {
            continue;
        }
        let dest = 4 * ((n / w + y) * 1280 + n % w + x);
        for channel in 0..3 {
            let v = u32::from(bytes[channel])
                + u32::from(sky[dest + channel]) * (255 - u32::from(bytes[3])) / 255;
            sky[dest + channel] = v.min(255) as u8;
        }
    }
    let mut out =
        std::fs::File::create(std::path::PathBuf::from(dir).join(format!("lyric-{name}.bgra")))
            .unwrap();
    out.write_all(&1280u32.to_le_bytes()).unwrap();
    out.write_all(&640u32.to_le_bytes()).unwrap();
    out.write_all(&sky).unwrap();
}
#[test]
fn lead_answer_and_shared_words_follow_their_own_timed_entries() {
    unsafe {
        RoInitialize(RO_INIT_MULTITHREADED).unwrap();
    }
    {
        let lyrics = format!(
            r#"<tt xmlns:ttm="http://www.w3.org/ns/ttml#metadata"><body>
        <p ttm:agent="a" begin="500ms" end="5080ms">{}<span ttm:role="x-bg">{}</span><span ttm:role="x-bg">{}</span></p>
        <p ttm:agent="b" begin="6500ms" end="10850ms">{}</p>
        <p ttm:agent="a" begin="8640ms" end="10850ms">{}</p>
        <p ttm:agent="a" begin="12500ms" end="17080ms">{}</p>
        <p ttm:agent="b" begin="13814ms" end="17320ms">{}</p>
        </body></tt>"#,
            spans_at(
                "我把晚风寄给你",
                &[500, 900, 1340, 1780, 2540, 3260, 3780, 5080]
            ),
            spans_at("我听", &[2760, 3250, 3750]),
            spans_at("见了", &[3750, 4290, 5080]),
            spans_at(
                "我在岸边留了灯",
                &[6500, 6980, 7430, 7900, 8570, 9060, 9680, 10850]
            ),
            spans_at("我看见了", &[8640, 9100, 9700, 10160, 10850]),
            spans_at(
                "我把晚风寄给你",
                &[12500, 12900, 13340, 13780, 14540, 15260, 15780, 17080]
            ),
            spans_at("风寄给你", &[13814, 14574, 15294, 15814, 17320])
        );
        let parsed = ttml(&lyrics).unwrap();
        assert_eq!(parsed[0].harmony_start, 2760);
        assert_eq!(parsed[0].harmony_words.len(), 4);
        assert_eq!(parsed[0].harmony_words[2].offset, 3);
        let arranged = arrange::voices(parsed, &[]);
        assert!(arranged[0].backing);
        assert!(arranged[1].parallel);
        let mut song = Lyrics::new(Score(arranged), &[]);
        let track = Track {
            playing: true,
            rate: 1.,
            ..Default::default()
        };
        let mut position = Position::default();
        let mut at = Place::default();
        for (time, tag) in [
            (850, ""),
            (1950, ""),
            (4050, "duet"),
            (6740, ""),
            (9970, "answer"),
            (12700, ""),
            (15960, "ensemble"),
        ] {
            let now = time as u64 + 8000;
            let (boundary, passage, drawn) = song.measure(time).unwrap();
            assert!(passage > 0.);
            position.setup(
                now,
                1,
                1,
                [0, 0, 1280, 640],
                [0; 4],
                [0; 4],
                [0; 4],
                [[0; 4]; 8],
                (0, 0),
                1.,
                passage,
            );
            at = position.resolve(now, boundary, drawn, None, false, false);
            assert!(song.frame(time, now, &track, true, &at, 1.));
            if time == 1950 {
                assert_eq!(song.p.response_page(time), -1);
            }
            if matches!(tag, "duet" | "answer") {
                assert!(song.p.response_page(time) >= 0);
            }
            if tag == "ensemble" {
                assert!(song.p.lead.line.ensemble && song.p.answer.is_none());
            }
            if !tag.is_empty() {
                draw(&song, &at, tag);
            }
        }
        assert!(song.frame(16010, 24010, &track, false, &at, 0.));
        let stamp = song.layer.last_present;
        assert!(song.frame(16026, 24026, &track, false, &at, 0.));
        assert_eq!(stamp, song.layer.last_present);
    }
    unsafe { RoUninitialize() }
}
