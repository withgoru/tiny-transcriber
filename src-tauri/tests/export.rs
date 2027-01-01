use tiny_transcriber_lib::export::{Format, file_name, render};
use tiny_transcriber_lib::storage::{Mode, Segment, Track};

fn segment(track: Track, start: f64, text: &str) -> Segment {
    Segment {
        track,
        start,
        end: start + 1.0,
        text: text.to_owned(),
    }
}

#[test]
fn writes_markdown_with_times_and_who_spoke() {
    let segments = [
        segment(Track::Mic, 3.2, "시작하겠습니다."),
        segment(Track::System, 3661.0, "네."),
    ];

    let text = render(
        "주간 회의",
        "2027-01-01 09:00",
        Mode::Online,
        &segments,
        Format::Markdown,
    );

    assert_eq!(
        text,
        "# 주간 회의\n\n2027-01-01 09:00\n\n\
         - [00:03] **내 마이크** 시작하겠습니다.\n\
         - [1:01:01] **컴퓨터 소리** 네.\n"
    );
}

#[test]
fn does_not_say_who_spoke_in_a_meeting_in_a_room() {
    let segments = [segment(Track::Mic, 0.0, "안녕하세요")];

    let text = render("회의", "날짜", Mode::InPerson, &segments, Format::Markdown);

    assert_eq!(text, "# 회의\n\n날짜\n\n- [00:00] 안녕하세요\n");
}

#[test]
fn writes_plain_text() {
    let segments = [segment(Track::Mic, 65.0, "안녕하세요")];

    let text = render("회의", "날짜", Mode::InPerson, &segments, Format::Text);
    let online = render("회의", "날짜", Mode::Online, &segments, Format::Text);

    assert_eq!(text, "회의\n날짜\n\n[01:05] 안녕하세요\n");
    assert_eq!(online, "회의\n날짜\n\n[01:05] 내 마이크: 안녕하세요\n");
}

#[test]
fn keeps_the_title_on_one_line() {
    let text = render("두 줄\n제목", "날짜", Mode::InPerson, &[], Format::Text);

    assert!(text.starts_with("두 줄 제목\n"), "{text}");
}

#[test]
fn names_the_file_after_the_meeting() {
    assert_eq!(file_name("주간 회의", Format::Markdown), "주간 회의.md");
    assert_eq!(file_name("회의 09:05", Format::Text), "회의 09-05.txt");
    assert_eq!(file_name("../a\\b\n", Format::Text), "-a-b.txt");
    assert_eq!(file_name(" .. ", Format::Text), "회의.txt");
    // A file name may take at most 255 bytes.
    assert!(file_name(&"가".repeat(200), Format::Markdown).len() <= 255);
}
