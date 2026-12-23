//! OpenSSH's questions, and the window's other messages and questions.
//!
//! A prompt always names the host it comes from, because a password dialog
//! is a target for spoofing. Typed answers always use a secure field: prompt
//! text comes partly from the server, so it never decides whether input is
//! shown. Answers live only in memory until they are written to kamui's
//! standard input, and the field is cleared when the prompt ends.

use rune::{El, col, el, row, text};
use rune_kit::{Button, ButtonVariant, Dialog, TextInput};

use super::model::{Model, PendingPrompt, PortStop};
use super::theme::{DESCRIPTION, Paint};
use crate::core::prompt::PromptKind;

/// The element that takes focus from a withdrawn prompt's dialog.
const WITHDRAWN: &str = "withdrawn";

pub fn title(prompt: &PendingPrompt) -> String {
    match prompt.prompt.kind {
        PromptKind::Confirm => format!("{} asks for permission", prompt.destination),
        _ => format!("SSH needs your answer to connect to {}", prompt.destination),
    }
}

/// Prompt text longer than this scrolls, so the answer field and buttons
/// stay in the window whatever a server sends.
fn is_long(text: &str) -> bool {
    text.lines().count() > 6 || text.chars().count() > 360
}

/// The prompt's text, in a scroll view when it is long.
fn prompt_text(text_el: El, text: &str, height: f32) -> El {
    if is_long(text) {
        col()
            .key("text-scroll")
            .w_full()
            .h(height)
            .scroll(rune::ScrollSpec {
                stick_bottom: false,
            })
            .scroll_edge_fade(10.0)
            .child(text_el)
    } else {
        text_el
    }
}

/// Why a question that took a withdrawn one's place isn't ready for typing.
fn replaced_notice(prompt: &PendingPrompt, withdrawn: &str) -> String {
    let action = match prompt.prompt.kind {
        PromptKind::Confirm => "choose a button",
        _ => "select the field",
    };
    format!(
        "The question from {withdrawn} was withdrawn before you answered it. To answer this one from {}, {action}.",
        prompt.destination
    )
}

/// The answer field and the two buttons, shared by the dialog and the
/// tour's inline card. Every handler names its prompt by serial, so a press
/// that began on a prompt kamui then withdrew can't answer the next one.
/// Typing has no such name, so a prompt that took a withdrawn one's place
/// says so, and takes no keys until the user picks its field or a button.
fn controls(p: Paint, m: &Model, prompt: &PendingPrompt) -> El {
    let serial = prompt.serial;
    let (accept, decline) = match prompt.prompt.kind {
        PromptKind::Confirm => ("Allow", "Deny"),
        _ => ("Continue", "Cancel"),
    };
    let accept = Button::new(accept)
        .variant(ButtonVariant::Contrast)
        .on_press(move |m: &mut Model| m.answer_prompt(serial))
        .build(p.k)
        .key("accept");
    let buttons = row()
        .key("buttons")
        .w_full()
        .gap(8.0)
        .justify_end()
        .child(
            Button::new(decline)
                .variant(ButtonVariant::Neutral)
                .on_press(move |m: &mut Model| m.decline_prompt(serial))
                .build(p.k)
                .key("decline"),
        )
        .child(if m.withdrawn.is_none() {
            accept.default_button()
        } else {
            accept
        });
    let mut body = col().key(format!("controls-{serial}")).w_full().gap(12.0);
    if let Some(withdrawn) = &m.withdrawn {
        body = body.child(
            text(replaced_notice(prompt, withdrawn))
                .key("replaced")
                .w_full()
                .font(DESCRIPTION)
                .color(p.strong())
                .wrap()
                .wrap_anywhere()
                // First in line for the dialog's focus, ahead of its close
                // button, which a typed space would press.
                .focusable(true)
                .tab_index(1),
        );
    }
    if prompt.prompt.kind != PromptKind::Confirm {
        body = body.child(
            TextInput::new(&m.answer)
                .secure()
                .label(format!("Answer for {}", prompt.destination))
                .width(None)
                .on_edit(|m: &mut Model| &mut m.answer)
                .on_submit(move |m: &mut Model, _| m.answer_prompt(serial))
                .build(p.k)
                .key("answer"),
        );
    }
    body.child(buttons)
}

/// The prompt as a card under the tour's host picker.
pub fn inline_prompt(p: Paint, m: &Model, prompt: &PendingPrompt) -> El {
    let body = prompt.prompt.text.trim();
    p.raised("prompt-card")
        .w_full()
        .padding(16.0)
        .gap(12.0)
        .role("group")
        .label(title(prompt))
        .child(
            col()
                .key("copy")
                .gap(4.0)
                .child(
                    text(title(prompt))
                        .key("title")
                        .font(p.k.ty.ui_medium)
                        .color(p.text())
                        .wrap(),
                )
                .child(prompt_text(
                    text(body)
                        .key("text")
                        .font(DESCRIPTION)
                        .color(p.muted())
                        .wrap()
                        .selectable(true),
                    body,
                    96.0,
                )),
        )
        .child(controls(p, m, prompt))
}

/// Everything that floats over the window: the front prompt (unless the
/// tour shows it inline), a sign-in link to confirm, and messages.
pub fn layer(p: Paint, m: &Model, inline: bool, layer: &mut Vec<El>) {
    if m.withdrawn.is_some() {
        // Rune gives focus back to what had it before a dialog, such as a
        // half-typed destination or a button. This takes it instead, unseen,
        // so the rest of the answer goes nowhere until the user picks a
        // control.
        layer.push(
            el().key(WITHDRAWN)
                .absolute(0.0, 0.0)
                .size(1.0, 1.0)
                .label(super::TITLE)
                .focusable(true)
                .tab_index(-1)
                .no_focus_ring(),
        );
    }
    if let Some(prompt) = m.front_prompt().filter(|_| !inline) {
        let serial = prompt.serial;
        let body = prompt.prompt.text.trim();
        Dialog::new(format!("prompt-{serial}"), title(prompt))
            .open(true)
            .fit()
            .width(460.0)
            .click_outside(false)
            .child(
                col()
                    .key("prompt-body")
                    .w_full()
                    .px(16.0)
                    .pb(16.0)
                    .gap(14.0)
                    .child(prompt_text(
                        text(body)
                            .key("text")
                            .font(p.k.ty.ui.lh(20.0))
                            .color(p.muted())
                            .wrap()
                            .selectable(true),
                        body,
                        200.0,
                    ))
                    .child(controls(p, m, prompt)),
            )
            .on_close(move |m: &mut Model| m.decline_prompt(serial))
            .build(p.k, layer);
        // Applies only if the prompt is withdrawn, when the element exists.
        if let Some(dialog) = layer.pop() {
            layer.push(dialog.focus_return(WITHDRAWN));
        }
        return;
    }
    if let Some(sign_in) = m.sign_ins.first() {
        let serial = sign_in.serial;
        // The server chooses the link, so its host shows on its own, whole:
        // breaks after each dot let a long one wrap rather than push its
        // real domain out of view.
        let host = sign_in
            .url
            .host_str()
            .unwrap_or_default()
            .replace('.', ".\u{200B}");
        let buttons = row()
            .key("buttons")
            .w_full()
            .gap(8.0)
            .justify_end()
            .child(
                Button::new("Cancel")
                    .variant(ButtonVariant::Neutral)
                    .on_press_tx(move |m: &mut Model, tx| m.answer_sign_in(serial, false, tx))
                    .build(p.k)
                    .key("cancel"),
            )
            .child(
                Button::new("Open link")
                    .variant(ButtonVariant::Contrast)
                    .on_press_tx(move |m: &mut Model, tx| m.answer_sign_in(serial, true, tx))
                    .build(p.k)
                    .key("open"),
            );
        Dialog::new(
            format!("sign-in-{serial}"),
            format!("Sign in to connect to {}?", sign_in.destination),
        )
        .open(true)
        .description("Open it only if you expect this host to ask for a sign-in.")
        .fit()
        .width(440.0)
        .child(
            col()
                .key(format!("sign-in-body-{serial}"))
                .w_full()
                .px(16.0)
                .pb(16.0)
                .gap(10.0)
                .child(
                    col()
                        .key("host")
                        .w_full()
                        .gap(2.0)
                        .child(
                            text("Opens a page on")
                                .key("label")
                                .font(DESCRIPTION)
                                .color(p.muted()),
                        )
                        .child(
                            text(host)
                                .key("sign-in-host")
                                .w_full()
                                .font(p.k.ty.ui_medium)
                                .color(p.strong())
                                .wrap()
                                .wrap_anywhere(),
                        ),
                )
                .child(
                    col().key("link-box").w_full().clip_soft(0.0).child(
                        text(sign_in.url.as_str())
                            .key("link")
                            .w_full()
                            .font(p.k.ty.mono)
                            .color(p.muted())
                            .wrap()
                            .max_lines(4)
                            .selectable(true),
                    ),
                )
                .child(buttons),
        )
        .on_close(move |m: &mut Model| m.sign_ins.retain(|s| s.serial != serial))
        .build(p.k, layer);
        return;
    }
    if let Some(stop) = &m.port_stop {
        port_stop_dialog(p, stop, m.platform.computer(), layer);
        return;
    }
    if let Some(note) = m.notes.first() {
        Dialog::new("note", &note.title)
            .open(true)
            .fit()
            .width(460.0)
            .child(
                col()
                    .key("note-body")
                    .w_full()
                    .px(16.0)
                    .pb(16.0)
                    .gap(14.0)
                    .child(
                        text(&note.detail)
                            .key("detail")
                            .font(p.k.ty.ui)
                            .color(p.muted())
                            .wrap()
                            .selectable(true),
                    )
                    .child(
                        row().key("buttons").w_full().justify_end().child(
                            Button::new("OK")
                                .variant(ButtonVariant::Contrast)
                                .on_press(Model::dismiss_note)
                                .build(p.k)
                                .key("ok")
                                .default_button(),
                        ),
                    ),
            )
            .on_close(Model::dismiss_note)
            .build(p.k, layer);
    }
}

/// Asks whether to stop mirroring ports for this session only or always,
/// which saves them in kamui's configuration for that destination.
fn port_stop_dialog(p: Paint, stop: &PortStop, computer: &str, layer: &mut Vec<El>) {
    let destination = &stop.destination;
    let (title, description, it) = match stop.ports.as_slice() {
        [port] => (
            format!("Stop mirroring localhost:{port}?"),
            format!(
                "The service keeps running on {destination}; only localhost:{port} on {computer} closes."
            ),
            "it",
        ),
        ports => {
            const SHOWN: usize = 8;
            let mut list = ports
                .iter()
                .take(SHOWN)
                .map(u16::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            if ports.len() > SHOWN {
                list.push_str(&format!(" and {} more", ports.len() - SHOWN));
            }
            (
                format!("Stop mirroring {} ports?", ports.len()),
                format!(
                    "The services keep running on {destination}; only their ports on {computer} close: {list}."
                ),
                "them",
            )
        }
    };
    let detail = format!(
        "This session stops {it} until the session ends or {destination} connects again, from Kamui or with ssh through Kamui's SSH hook.\nAlways also saves {it} in Kamui's configuration, so later sessions to {destination} skip {it} too."
    );
    let buttons = row()
        .key("buttons")
        .w_full()
        .gap(8.0)
        .justify_end()
        .child(
            Button::new("Cancel")
                .variant(ButtonVariant::Neutral)
                .on_press(Model::cancel_stop_ports)
                .build(p.k)
                .key("cancel"),
        )
        .child(
            Button::new("This session")
                .variant(ButtonVariant::Neutral)
                .on_press(|m: &mut Model| m.stop_ports(false))
                .build(p.k)
                .key("session"),
        )
        .child(
            Button::new("Always")
                .variant(ButtonVariant::Contrast)
                .on_press(|m: &mut Model| m.stop_ports(true))
                .build(p.k)
                .key("always"),
        );
    Dialog::new("port-stop", title)
        .open(true)
        .fit()
        .width(460.0)
        .child(
            col()
                .key("port-stop-body")
                .w_full()
                .px(16.0)
                .pb(16.0)
                .gap(14.0)
                .child(
                    text(description)
                        .key("description")
                        .font(p.k.ty.ui.lh(20.0))
                        .color(p.muted())
                        .wrap(),
                )
                .child(
                    text(detail)
                        .key("detail")
                        .font(DESCRIPTION)
                        .color(p.muted())
                        .wrap(),
                )
                .child(buttons),
        )
        .on_close(Model::cancel_stop_ports)
        .build(p.k, layer);
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};

    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    use super::super::model::Page;
    use super::super::onboarding::{Step, Tour};
    use super::super::scenes::Recorder;
    use super::super::{SIZE, prompt_is_inline, scenes, view};
    use super::*;
    use crate::core::KamuiError;
    use crate::core::prompt::{PromptResponder, SshPrompt};
    use crate::core::runner::CommandInput;

    type Written = Arc<Mutex<String>>;

    /// Sends prompt `id`, whose reply lands in the returned string.
    fn ask(m: &mut Model, destination: &str, id: i64, kind: PromptKind) -> Written {
        let input = CommandInput::new();
        let written = Written::default();
        let sink = written.clone();
        input.attach(Box::new(move |data: &[u8]| {
            sink.lock()
                .unwrap()
                .push_str(&String::from_utf8_lossy(data));
            Ok(())
        }));
        m.prompt_arrived(
            destination,
            SshPrompt {
                id,
                kind,
                text: "Password: ".into(),
            },
            PromptResponder::new(id, input),
        );
        written
    }

    fn answered(id: i64, answer: &str) -> String {
        format!("{{\"answer\":\"{answer}\",\"id\":{id}}}\n")
    }

    /// A window that was already open, with nothing asked yet.
    fn window(m: Model) -> Runtime<Model> {
        let mut rt = Runtime::new(
            m,
            view,
            SIZE,
            Env {
                system_dark: false,
                scale: 2.0,
            },
        );
        // As on Linux, where Tab visits buttons too.
        rt.set_tab_visits_controls(true);
        settle(&mut rt);
        rt
    }

    fn settle(rt: &mut Runtime<Model>) {
        for _ in 0..60 {
            rt.frame(1.0 / 60.0);
        }
    }

    fn arrive(rt: &mut Runtime<Model>, host: &str, id: i64, kind: PromptKind) -> Written {
        let mut written = None;
        rt.update(|m, _| written = Some(ask(m, host, id, kind)));
        rt.frame(1.0 / 60.0);
        written.unwrap()
    }

    fn event(key: Key) -> KeyEvent {
        KeyEvent {
            key,
            mods: Mods::default(),
        }
    }

    fn key(rt: &mut Runtime<Model>, key: Key) {
        rt.key(event(key));
        rt.frame(1.0 / 60.0);
    }

    fn type_text(rt: &mut Runtime<Model>, text: &str) {
        for c in text.chars() {
            key(rt, Key::Text(c.to_string()));
        }
    }

    fn tour() -> Model {
        let (mut m, _) = scenes::recorded();
        m.loaded = true;
        m.hosts = vec!["pi".into(), "lab".into()];
        m.pending.insert("pi".into());
        let mut tour = Tour::at(Step::Connect);
        tour.host = Some("pi".into());
        m.tour = Some(tour);
        m
    }

    #[test]
    fn a_question_takes_typing_and_return_as_soon_as_it_opens() {
        let mut rt = window(scenes::fixture());
        let written = arrive(&mut rt, "pi", 1, PromptKind::Secret);
        assert!(rt.has_secure_focus(), "the answer field has focus");
        type_text(&mut rt, "hunter2");
        assert!(
            !rt.elements()
                .iter()
                .any(|e| e.text.as_deref().is_some_and(|t| t.contains("hunter2"))),
            "the answer stays masked"
        );
        key(&mut rt, Key::Enter);
        assert_eq!(*written.lock().unwrap(), answered(1, "hunter2"));
        assert_eq!(rt.state.answer.text, "");
    }

    #[test]
    fn the_tours_question_takes_typing_and_return_as_soon_as_it_opens() {
        let mut rt = window(tour());
        let written = arrive(&mut rt, "pi", 1, PromptKind::Secret);
        assert!(prompt_is_inline(&rt.state));
        type_text(&mut rt, "hunter2");
        key(&mut rt, Key::Enter);
        assert_eq!(*written.lock().unwrap(), answered(1, "hunter2"));
    }

    #[test]
    fn a_window_that_opens_on_a_question_focuses_its_answer() {
        let mut m = scenes::fixture();
        let written = ask(&mut m, "pi", 1, PromptKind::Secret);
        let mut rt = window(m);
        type_text(&mut rt, "hunter2");
        key(&mut rt, Key::Enter);
        assert_eq!(*written.lock().unwrap(), answered(1, "hunter2"));
    }

    #[test]
    fn each_queued_question_focuses_its_own_empty_answer() {
        let mut rt = window(scenes::fixture());
        let first = arrive(&mut rt, "pi", 1, PromptKind::Secret);
        let confirm = arrive(&mut rt, "lab", 2, PromptKind::Confirm);
        let last = arrive(&mut rt, "reyna", 3, PromptKind::Secret);
        type_text(&mut rt, "one");
        key(&mut rt, Key::Enter);
        // Return still held from the first answer answers nothing else.
        rt.repeat_key(event(Key::Enter));
        settle(&mut rt);
        assert_eq!(*first.lock().unwrap(), answered(1, "one"));
        assert_eq!(*confirm.lock().unwrap(), "");
        assert!(!rt.has_secure_focus(), "a confirmation has no field");
        key(&mut rt, Key::Enter);
        assert_eq!(*confirm.lock().unwrap(), answered(2, "yes"));
        rt.repeat_key(event(Key::Enter));
        settle(&mut rt);
        assert_eq!(*last.lock().unwrap(), "");
        type_text(&mut rt, "three");
        key(&mut rt, Key::Enter);
        assert_eq!(*last.lock().unwrap(), answered(3, "three"));
    }

    fn withdraw(rt: &mut Runtime<Model>, host: &'static str, id: i64) {
        rt.update(move |m, _| m.prompt_withdrawn(host, id));
        rt.frame(1.0 / 60.0);
    }

    fn click(rt: &mut Runtime<Model>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no {key}"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
    }

    #[test]
    fn typing_for_a_withdrawn_question_never_reaches_the_next_one() {
        // Lab's question is a dialog in both; the tour shows pi's inline.
        for m in [scenes::fixture(), tour()] {
            let mut rt = window(m);
            let first = arrive(&mut rt, "pi", 1, PromptKind::Secret);
            let next = arrive(&mut rt, "lab", 1, PromptKind::Secret);
            type_text(&mut rt, "open ");
            withdraw(&mut rt, "pi", 1);
            // A space would press a focused button, and Return the default.
            type_text(&mut rt, "sesame now");
            key(&mut rt, Key::Enter);
            settle(&mut rt);
            type_text(&mut rt, " x");
            key(&mut rt, Key::Enter);
            assert_eq!(*first.lock().unwrap(), "");
            assert_eq!(*next.lock().unwrap(), "");
            assert_eq!(rt.state.prompts.len(), 1, "lab still waits");
            assert_eq!(rt.state.answer.text, "");
            assert!(rt.find("replaced").is_some(), "the window says why");

            click(&mut rt, "answer");
            assert!(rt.has_secure_focus());
            type_text(&mut rt, "lab pass");
            key(&mut rt, Key::Enter);
            assert_eq!(*next.lock().unwrap(), answered(1, "lab pass"));
        }
    }

    #[test]
    fn tab_reaches_a_replacement_questions_field() {
        // Here the replacement comes from the same host, so the tour shows it
        // inline too. Tab visits only fields on a Mac by default.
        let cases: [(fn() -> Model, bool); 2] = [(scenes::fixture, false), (tour, true)];
        for (model, inline) in cases {
            for tab_visits_controls in [true, false] {
                let mut rt = window(model());
                rt.set_tab_visits_controls(tab_visits_controls);
                arrive(&mut rt, "pi", 1, PromptKind::Secret);
                let next = arrive(&mut rt, "pi", 2, PromptKind::Secret);
                type_text(&mut rt, "one");
                withdraw(&mut rt, "pi", 1);
                type_text(&mut rt, " more");
                key(&mut rt, Key::Enter);
                settle(&mut rt);
                assert_eq!(prompt_is_inline(&rt.state), inline);
                assert_eq!(*next.lock().unwrap(), "");
                assert_eq!(rt.state.answer.text, "");
                // The tour's page has other controls before the field.
                for _ in 0..12 {
                    if !rt.has_secure_focus() {
                        key(&mut rt, Key::Tab);
                    }
                }
                assert!(rt.has_secure_focus());
                type_text(&mut rt, "two");
                key(&mut rt, Key::Enter);
                assert_eq!(*next.lock().unwrap(), answered(2, "two"));
            }
        }
    }

    #[test]
    fn typing_for_a_withdrawn_question_never_allows_a_confirmation() {
        let mut rt = window(scenes::fixture());
        arrive(&mut rt, "pi", 1, PromptKind::Secret);
        let confirm = arrive(&mut rt, "lab", 2, PromptKind::Confirm);
        let last = arrive(&mut rt, "reyna", 3, PromptKind::Secret);
        type_text(&mut rt, "open");
        withdraw(&mut rt, "pi", 1);
        type_text(&mut rt, " sesame");
        key(&mut rt, Key::Enter);
        settle(&mut rt);
        key(&mut rt, Key::Enter);
        assert_eq!(*confirm.lock().unwrap(), "");
        // From the notice, past the close button and Deny, to Allow.
        for _ in 0..3 {
            key(&mut rt, Key::Tab);
        }
        key(&mut rt, Key::Text(" ".into()));
        assert_eq!(*confirm.lock().unwrap(), answered(2, "yes"));
        // Answering on purpose brings the next question up as usual.
        type_text(&mut rt, "three");
        key(&mut rt, Key::Enter);
        assert_eq!(*last.lock().unwrap(), answered(3, "three"));
    }

    #[test]
    fn a_host_that_ends_leaves_the_next_question_waiting_but_cancel_does_not() {
        let queue = || {
            let mut rt = window(scenes::fixture());
            arrive(&mut rt, "pi", 1, PromptKind::Secret);
            arrive(&mut rt, "pi", 2, PromptKind::Secret);
            let lab = arrive(&mut rt, "lab", 1, PromptKind::Secret);
            type_text(&mut rt, "half");
            (rt, lab)
        };
        let (mut rt, lab) = queue();
        rt.update(|m, tx| m.connect_finished("pi", Ok(Vec::new()), tx));
        rt.frame(1.0 / 60.0);
        type_text(&mut rt, "way");
        key(&mut rt, Key::Enter);
        assert_eq!(*lab.lock().unwrap(), "");

        let (mut rt, lab) = queue();
        key(&mut rt, Key::Escape);
        type_text(&mut rt, "mine");
        key(&mut rt, Key::Enter);
        assert_eq!(*lab.lock().unwrap(), answered(1, "mine"));
    }

    #[test]
    fn keys_before_the_window_redraws_never_reach_the_next_question() {
        for kind in [PromptKind::Secret, PromptKind::Confirm] {
            let mut rt = window(scenes::fixture());
            arrive(&mut rt, "pi", 1, PromptKind::Secret);
            let next = arrive(&mut rt, "lab", 1, kind);
            type_text(&mut rt, "hun");
            rt.update(|m, _| m.prompt_withdrawn("pi", 1));
            for c in ["t", "e", "r", " ", "2"] {
                rt.key(event(Key::Text(c.into())));
            }
            rt.key(event(Key::Enter));
            settle(&mut rt);
            assert_eq!(*next.lock().unwrap(), "");
            assert_eq!(rt.state.answer.text, "");
            assert!(!rt.has_secure_focus());
        }
    }

    #[test]
    fn typing_for_a_withdrawn_question_never_reaches_one_that_arrives_later() {
        for model in [scenes::fixture, tour] {
            // The same host's next question shows inline in the tour.
            for (host, kind) in [
                ("lab", PromptKind::Secret),
                ("lab", PromptKind::Confirm),
                ("pi", PromptKind::Secret),
            ] {
                let mut rt = window(model());
                let first = arrive(&mut rt, "pi", 1, PromptKind::Secret);
                type_text(&mut rt, "open ");
                withdraw(&mut rt, "pi", 1);
                assert!(rt.state.prompts.is_empty());
                type_text(&mut rt, "ses");
                settle(&mut rt);
                let next = arrive(&mut rt, host, 2, kind);
                let last = arrive(&mut rt, "reyna", 3, PromptKind::Secret);
                type_text(&mut rt, "ame now");
                key(&mut rt, Key::Enter);
                settle(&mut rt);
                key(&mut rt, Key::Enter);
                assert_eq!(*first.lock().unwrap(), "");
                assert_eq!(*next.lock().unwrap(), "");
                assert_eq!(rt.state.prompts.len(), 2, "both still wait");
                assert_eq!(rt.state.answer.text, "");
                assert!(rt.find("replaced").is_some(), "the window says why");

                if kind == PromptKind::Confirm {
                    click(&mut rt, "accept");
                    assert_eq!(*next.lock().unwrap(), answered(2, "yes"));
                } else {
                    click(&mut rt, "answer");
                    type_text(&mut rt, "two");
                    key(&mut rt, Key::Enter);
                    assert_eq!(*next.lock().unwrap(), answered(2, "two"));
                }
                // Only the question that followed the withdrawal waited.
                assert!(rt.find("replaced").is_none());
                type_text(&mut rt, "three");
                key(&mut rt, Key::Enter);
                assert_eq!(*last.lock().unwrap(), answered(3, "three"));
            }
        }
    }

    #[test]
    fn a_new_connections_question_takes_typing_after_a_withdrawn_one() {
        for host in ["pi", "lab"] {
            let mut rt = window(scenes::fixture());
            rt.update(|m, _| {
                m.connect("pi");
            });
            arrive(&mut rt, "pi", 1, PromptKind::Secret);
            type_text(&mut rt, "half");
            rt.update(|m, tx| m.connect_finished("pi", Err(KamuiError::ExecutableNotFound), tx));
            settle(&mut rt);
            rt.update(|m, _| {
                m.notes.clear();
                assert_eq!(m.connect(host), Some(host.into()));
            });
            settle(&mut rt);
            let written = arrive(&mut rt, host, 1, PromptKind::Secret);
            assert!(rt.has_secure_focus());
            assert!(rt.find("replaced").is_none());
            type_text(&mut rt, "hunter2");
            key(&mut rt, Key::Enter);
            assert_eq!(*written.lock().unwrap(), answered(1, "hunter2"));
        }
    }

    #[test]
    fn only_a_new_connection_with_nothing_asked_ends_the_wait() {
        // Connecting to a host that is already connecting starts nothing.
        let mut rt = window(scenes::fixture());
        rt.update(|m, _| {
            m.connect("lab");
        });
        arrive(&mut rt, "pi", 1, PromptKind::Secret);
        withdraw(&mut rt, "pi", 1);
        rt.update(|m, _| {
            m.connect("lab");
        });
        let lab = arrive(&mut rt, "lab", 1, PromptKind::Secret);
        // A connection started now, say from the menu, isn't an answer to
        // the question already waiting.
        rt.update(|m, _| {
            m.connect("reyna");
        });
        settle(&mut rt);
        type_text(&mut rt, "rest");
        key(&mut rt, Key::Enter);
        assert_eq!(*lab.lock().unwrap(), "");
        assert_eq!(rt.state.answer.text, "");
        assert!(rt.find("replaced").is_some());
    }

    /// The tour's Connect step, with nothing typed or picked yet.
    fn picker() -> (Runtime<Model>, Rc<Recorder>) {
        let (mut m, recorder) = scenes::recorded();
        m.executable = Some("/usr/bin/kamui".into());
        m.loaded = true;
        m.hosts = vec!["pi".into(), "lab".into()];
        m.tour = Some(Tour::at(Step::Connect));
        (window(m), recorder)
    }

    fn connections(recorder: &Recorder) -> Vec<String> {
        recorder
            .calls()
            .into_iter()
            .filter(|c| c.starts_with("connect "))
            .collect()
    }

    /// Connects from the tour, typing `host` in the field or picking its row.
    fn start(rt: &mut Runtime<Model>, host: &str, typed: bool) {
        if typed {
            click(rt, "destination");
            type_text(rt, host);
        } else {
            click(rt, &format!("host-{host}"));
        }
        key(rt, Key::Enter);
        settle(rt);
    }

    fn fail(rt: &mut Runtime<Model>, host: &'static str) {
        rt.update(move |m, tx| {
            m.connect_finished(host, Err(KamuiError::CommandFailed("closed".into())), tx);
        });
    }

    #[test]
    fn typing_for_a_failed_tour_connection_never_reaches_the_picker() {
        for typed in [true, false] {
            // kamui may withdraw the question before the connection ends, and
            // keys may arrive before the window redraws.
            for (withdrawn_first, redrawn) in [(false, true), (false, false), (true, true)] {
                let case = format!("typed {typed}, {withdrawn_first}, {redrawn}");
                let (mut rt, recorder) = picker();
                start(&mut rt, "pi", typed);
                assert_eq!(connections(&recorder), ["connect pi"], "{case}");
                let written = arrive(&mut rt, "pi", 1, PromptKind::Secret);
                assert!(rt.has_secure_focus(), "{case}");
                type_text(&mut rt, "open ");
                if withdrawn_first {
                    withdraw(&mut rt, "pi", 1);
                    type_text(&mut rt, "ses");
                    settle(&mut rt);
                }
                fail(&mut rt, "pi");
                if redrawn {
                    settle(&mut rt);
                }
                for c in "ame now".chars() {
                    rt.key(event(Key::Text(c.to_string())));
                }
                rt.key(event(Key::Enter));
                settle(&mut rt);
                type_text(&mut rt, " x");
                key(&mut rt, Key::Enter);
                settle(&mut rt);

                assert_eq!(
                    rt.state.destination.text,
                    if typed { "pi" } else { "" },
                    "{case}"
                );
                assert_eq!(rt.state.answer.text, "", "{case}");
                assert!(
                    !rt.elements().iter().any(|e| e
                        .text
                        .as_deref()
                        .is_some_and(|t| t.contains("ame") || t.contains("now"))),
                    "{case}: nothing shows the rest of the answer"
                );
                assert_eq!(connections(&recorder), ["connect pi"], "{case}");
                assert_eq!(*written.lock().unwrap(), "", "{case}");
                assert!(rt.find("failure").is_some(), "{case}: the page says why");

                // Try again connects to the same host, whose question takes
                // typing as usual.
                click(&mut rt, "connect");
                settle(&mut rt);
                assert_eq!(
                    connections(&recorder),
                    ["connect pi", "connect pi"],
                    "{case}"
                );
                let retried = arrive(&mut rt, "pi", 2, PromptKind::Secret);
                type_text(&mut rt, "hunter2");
                key(&mut rt, Key::Enter);
                assert_eq!(*retried.lock().unwrap(), answered(2, "hunter2"), "{case}");
            }
        }
    }

    #[test]
    fn return_connects_again_once_the_user_picks_or_types_a_host() {
        for typed in [true, false] {
            for retype in [true, false] {
                let (mut rt, recorder) = picker();
                start(&mut rt, "pi", typed);
                arrive(&mut rt, "pi", 1, PromptKind::Secret);
                type_text(&mut rt, "half");
                fail(&mut rt, "pi");
                settle(&mut rt);
                if retype {
                    click(&mut rt, "destination");
                    rt.key(event(Key::Command('a')));
                    // Validation still answers on the page.
                    type_text(&mut rt, "-lab");
                    key(&mut rt, Key::Enter);
                    settle(&mut rt);
                    assert_eq!(connections(&recorder), ["connect pi"]);
                    assert!(rt.state.failures.contains_key("-lab"));
                    rt.key(event(Key::Command('a')));
                    type_text(&mut rt, "lab");
                    key(&mut rt, Key::Enter);
                } else {
                    start(&mut rt, "lab", false);
                }
                assert_eq!(connections(&recorder), ["connect pi", "connect lab"]);
            }
        }
    }

    #[test]
    fn a_tour_connection_that_fails_after_its_answer_keeps_the_field_ready() {
        let (mut rt, recorder) = picker();
        start(&mut rt, "pi", true);
        let written = arrive(&mut rt, "pi", 1, PromptKind::Secret);
        type_text(&mut rt, "wrong");
        key(&mut rt, Key::Enter);
        assert_eq!(*written.lock().unwrap(), answered(1, "wrong"));
        fail(&mut rt, "pi");
        settle(&mut rt);
        type_text(&mut rt, "2");
        key(&mut rt, Key::Enter);
        assert_eq!(connections(&recorder), ["connect pi", "connect pi2"]);
    }

    /// The sessions window's Connect page, with nothing typed yet.
    fn connect_page() -> (Runtime<Model>, Rc<Recorder>) {
        let (mut rt, recorder) = picker();
        rt.update(|m, _| m.tour = None);
        settle(&mut rt);
        (rt, recorder)
    }

    /// How another host's question ends while the user answers it.
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Ending {
        Withdrawn,
        /// The connection fails too, which a message reports.
        Failed,
        /// A second question waits behind it, and is withdrawn as well.
        Queued,
    }

    /// Types past the end of a dialog opened over a half-typed destination.
    fn type_past_a_dialog(open: fn() -> (Runtime<Model>, Rc<Recorder>), ending: Ending) {
        // What had focus when the dialog opened: the field, or a control
        // Tab reached after it, which a space would press.
        for tabs in 0..3 {
            for redrawn in [true, false] {
                let case = format!("{tabs} tabs, {ending:?}, redrawn {redrawn}");
                let (mut rt, recorder) = open();
                click(&mut rt, "destination");
                type_text(&mut rt, "la");
                for _ in 0..tabs {
                    key(&mut rt, Key::Tab);
                }
                let written = arrive(&mut rt, "reyna", 1, PromptKind::Secret);
                assert!(!prompt_is_inline(&rt.state), "{case}");
                assert!(rt.has_secure_focus(), "{case}");
                if ending == Ending::Queued {
                    arrive(&mut rt, "reyna", 2, PromptKind::Secret);
                }
                type_text(&mut rt, "open ");
                match ending {
                    Ending::Failed => fail(&mut rt, "reyna"),
                    _ => rt.update(|m, _| m.prompt_withdrawn("reyna", 1)),
                }
                if redrawn {
                    settle(&mut rt);
                }
                for c in "tail end".chars() {
                    rt.key(event(Key::Text(c.to_string())));
                }
                rt.key(event(Key::Enter));
                settle(&mut rt);
                if ending == Ending::Queued {
                    withdraw(&mut rt, "reyna", 2);
                }
                type_text(&mut rt, " x y");
                key(&mut rt, Key::Enter);

                assert_eq!(rt.state.destination.text, "la", "{case}");
                assert_eq!(rt.state.answer.text, "", "{case}");
                assert_eq!(connections(&recorder), [""; 0], "{case}");
                assert_eq!(*written.lock().unwrap(), "", "{case}");
                assert_eq!(rt.state.page, Page::Connect, "{case}");

                // The page keeps what the user typed, and works as soon as
                // they return to it.
                rt.update(|m, _| m.notes.clear());
                settle(&mut rt);
                click(&mut rt, "destination");
                key(&mut rt, Key::End);
                type_text(&mut rt, "b");
                key(&mut rt, Key::Enter);
                assert_eq!(connections(&recorder), ["connect lab"], "{case}");
            }
        }
    }

    #[test]
    fn typing_for_a_withdrawn_dialog_never_reaches_the_tour() {
        type_past_a_dialog(picker, Ending::Withdrawn);
    }

    #[test]
    fn typing_for_a_failed_dialog_never_reaches_the_tour() {
        type_past_a_dialog(picker, Ending::Failed);
    }

    #[test]
    fn typing_for_a_queued_dialog_never_reaches_the_tour() {
        type_past_a_dialog(picker, Ending::Queued);
    }

    #[test]
    fn typing_for_a_withdrawn_dialog_never_reaches_the_connect_page() {
        type_past_a_dialog(connect_page, Ending::Withdrawn);
    }

    #[test]
    fn typing_for_a_failed_dialog_never_reaches_the_connect_page() {
        type_past_a_dialog(connect_page, Ending::Failed);
    }

    #[test]
    fn typing_for_a_queued_dialog_never_reaches_the_connect_page() {
        type_past_a_dialog(connect_page, Ending::Queued);
    }

    #[test]
    fn the_connect_button_still_works_after_a_withdrawn_dialog() {
        for open in [picker as fn() -> _, connect_page] {
            let (mut rt, recorder) = open();
            click(&mut rt, "destination");
            type_text(&mut rt, "work");
            arrive(&mut rt, "reyna", 1, PromptKind::Confirm);
            withdraw(&mut rt, "reyna", 1);
            settle(&mut rt);
            key(&mut rt, Key::Enter);
            assert_eq!(connections(&recorder), [""; 0]);
            click(&mut rt, "connect");
            assert_eq!(connections(&recorder), ["connect work"]);
        }
    }

    #[test]
    fn typing_for_a_withdrawn_dialog_never_picks_or_connects_to_a_tour_host() {
        // A space presses a focused host row, which would let Return connect.
        let (mut rt, recorder) = picker();
        click(&mut rt, "host-pi");
        arrive(&mut rt, "reyna", 1, PromptKind::Secret);
        type_text(&mut rt, "open");
        withdraw(&mut rt, "reyna", 1);
        type_text(&mut rt, " sesame");
        key(&mut rt, Key::Enter);
        assert_eq!(connections(&recorder), [""; 0]);
        click(&mut rt, "host-pi");
        key(&mut rt, Key::Enter);
        assert_eq!(connections(&recorder), ["connect pi"]);
    }

    #[test]
    fn a_dialog_the_user_ends_returns_to_the_destination_field() {
        for open in [picker as fn() -> _, connect_page] {
            for last in [Key::Enter, Key::Escape] {
                let (mut rt, recorder) = open();
                click(&mut rt, "destination");
                type_text(&mut rt, "la");
                arrive(&mut rt, "reyna", 1, PromptKind::Secret);
                type_text(&mut rt, "hunter2");
                key(&mut rt, last);
                settle(&mut rt);
                type_text(&mut rt, "b");
                key(&mut rt, Key::Enter);
                assert_eq!(connections(&recorder), ["connect lab"]);
            }
        }
    }

    #[test]
    fn a_question_withdrawn_behind_the_front_one_changes_nothing() {
        let mut rt = window(scenes::fixture());
        let first = arrive(&mut rt, "pi", 1, PromptKind::Secret);
        arrive(&mut rt, "lab", 1, PromptKind::Secret);
        type_text(&mut rt, "hun");
        withdraw(&mut rt, "lab", 1);
        type_text(&mut rt, "ter2");
        key(&mut rt, Key::Enter);
        assert_eq!(*first.lock().unwrap(), answered(1, "hunter2"));
    }

    #[test]
    fn a_question_leaves_focus_where_the_user_moves_it() {
        for m in [scenes::fixture(), tour()] {
            let mut rt = window(m);
            let written = arrive(&mut rt, "pi", 1, PromptKind::Secret);
            type_text(&mut rt, "half");
            key(&mut rt, Key::Tab);
            assert!(!rt.has_secure_focus());
            // The window redraws, and another question joins the queue.
            arrive(&mut rt, "lab", 2, PromptKind::Secret);
            settle(&mut rt);
            type_text(&mut rt, "x");
            assert!(!rt.has_secure_focus());
            assert_eq!(rt.state.answer.text, "half");
            rt.key(KeyEvent {
                key: Key::Tab,
                mods: Mods {
                    shift: true,
                    ..Mods::default()
                },
            });
            settle(&mut rt);
            type_text(&mut rt, "way");
            key(&mut rt, Key::Enter);
            assert_eq!(*written.lock().unwrap(), answered(1, "halfway"));
        }
    }

    #[test]
    fn escape_cancels_a_question_being_answered() {
        let mut rt = window(scenes::fixture());
        let written = arrive(&mut rt, "pi", 1, PromptKind::Secret);
        type_text(&mut rt, "half");
        key(&mut rt, Key::Escape);
        assert!(rt.state.prompts.is_empty());
        assert_eq!(rt.state.answer.text, "");
        assert!(!written.lock().unwrap().contains("half"));
    }
}
