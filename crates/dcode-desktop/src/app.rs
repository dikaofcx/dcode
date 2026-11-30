use crate::session::{spawn_worker, UiEvent, WorkerCommand};
use dcode_core::Approval;
use gtk::glib;
use gtk::prelude::*;
use gtk4 as gtk;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;
use tokio::sync::oneshot;

pub fn run(smoke_test: bool) {
    let application = gtk::Application::builder()
        .application_id("dev.dcode.desktop")
        .build();
    application.connect_activate(move |application| build_window(application, smoke_test));
    let _ = application.run_with_args(&["dcode-desktop"]);
}

fn build_window(application: &gtk::Application, smoke_test: bool) {
    let (ui_tx, ui_rx) = mpsc::channel();
    let initial_workspace = std::env::var_os("DCODE_WORKSPACE")
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    let worker = spawn_worker(initial_workspace.clone(), ui_tx);

    let window = gtk::ApplicationWindow::builder()
        .application(application)
        .title("Dcode")
        .default_width(1040)
        .default_height(760)
        .build();

    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let header = gtk::HeaderBar::new();
    let title = gtk::Label::new(Some("Dcode"));
    title.add_css_class("title-2");
    header.set_title_widget(Some(&title));
    let project_button = gtk::Button::with_label("Open project");
    header.pack_start(&project_button);
    let model_label = gtk::Label::new(Some("Loading settings…"));
    model_label.add_css_class("dim-label");
    header.pack_end(&model_label);
    root.append(&header);

    let transcript = gtk::TextView::new();
    transcript.set_editable(false);
    transcript.set_cursor_visible(false);
    transcript.set_wrap_mode(gtk::WrapMode::WordChar);
    transcript.set_left_margin(22);
    transcript.set_right_margin(22);
    transcript.set_top_margin(18);
    transcript.set_bottom_margin(18);
    let transcript_buffer = transcript.buffer();
    transcript_buffer.set_text(
        "Choose a project folder, then send a prompt. Dcode keeps the session open across turns.\n\nTool actions require explicit approval unless a project permission rule already allows or denies them.\n\n",
    );
    let scrolled = gtk::ScrolledWindow::builder()
        .hexpand(true)
        .vexpand(true)
        .child(&transcript)
        .build();
    root.append(&scrolled);

    let status = gtk::Label::new(Some("Opening project…"));
    status.set_xalign(0.0);
    status.add_css_class("dim-label");
    status.set_margin_start(18);
    status.set_margin_end(18);
    status.set_margin_top(8);
    status.set_margin_bottom(8);
    root.append(&status);

    let composer_row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    composer_row.set_margin_start(16);
    composer_row.set_margin_end(16);
    composer_row.set_margin_top(8);
    composer_row.set_margin_bottom(16);
    let composer = gtk::TextView::new();
    composer.set_wrap_mode(gtk::WrapMode::WordChar);
    composer.set_left_margin(10);
    composer.set_right_margin(10);
    composer.set_top_margin(8);
    composer.set_bottom_margin(8);
    composer.set_size_request(-1, 84);
    composer.set_hexpand(true);
    composer.set_vexpand(false);
    composer.set_accepts_tab(false);
    composer.set_tooltip_text(Some("Type a prompt. Use Send to submit it."));
    let composer_scroll = gtk::ScrolledWindow::builder()
        .hexpand(true)
        .min_content_height(84)
        .max_content_height(140)
        .child(&composer)
        .build();
    composer_row.append(&composer_scroll);
    let button_column = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let send_button = gtk::Button::with_label("Send");
    send_button.add_css_class("suggested-action");
    let cancel_button = gtk::Button::with_label("Cancel");
    cancel_button.set_sensitive(false);
    button_column.append(&send_button);
    button_column.append(&cancel_button);
    composer_row.append(&button_column);
    root.append(&composer_row);
    window.set_child(Some(&root));

    let choose_window = window.clone();
    let choose_status = status.clone();
    let choose_worker = worker.clone();
    project_button.connect_clicked(move |_| {
        let chooser = gtk::FileChooserNative::new(
            Some("Open Dcode project"),
            Some(&choose_window),
            gtk::FileChooserAction::SelectFolder,
            Some("Open project"),
            Some("Cancel"),
        );
        let response_status = choose_status.clone();
        let response_worker = choose_worker.clone();
        chooser.connect_response(move |dialog, response| {
            if response == gtk::ResponseType::Accept {
                if let Some(path) = dialog.file().and_then(|file| file.path()) {
                    response_status.set_text("Opening selected project…");
                    let _ = response_worker.send(WorkerCommand::SwitchWorkspace(path));
                }
            }
            dialog.destroy();
        });
        chooser.show();
    });

    let send_buffer = composer.buffer();
    let send_transcript = transcript_buffer.clone();
    let send_status = status.clone();
    let send_cancel = cancel_button.clone();
    let send_project = project_button.clone();
    let send_worker = worker.clone();
    let send_button_for_callback = send_button.clone();
    send_button.connect_clicked(move |_| {
        let start = send_buffer.start_iter();
        let end = send_buffer.end_iter();
        let prompt = send_buffer.text(&start, &end, false).trim().to_owned();
        if prompt.is_empty() {
            return;
        }
        send_buffer.set_text("");
        append_text(&send_transcript, &format!("You\n{prompt}\n\nDcode\n"));
        send_status.set_text("Sending prompt to model…");
        send_button_for_callback.set_sensitive(false);
        send_cancel.set_sensitive(true);
        send_project.set_sensitive(false);
        if send_worker.send(WorkerCommand::Prompt(prompt)).is_err() {
            send_status.set_text("The Dcode session worker stopped.");
            send_button_for_callback.set_sensitive(true);
            send_cancel.set_sensitive(false);
            send_project.set_sensitive(true);
        }
    });

    let cancel_worker = worker.clone();
    let cancel_status = status.clone();
    let cancel_button_ref = cancel_button.clone();
    cancel_button.connect_clicked(move |_| {
        if cancel_worker.send(WorkerCommand::Cancel).is_ok() {
            cancel_status.set_text("Cancelling current task…");
            cancel_button_ref.set_sensitive(false);
        }
    });

    let event_window = window.clone();
    let event_status = status.clone();
    let event_model = model_label.clone();
    let event_buffer = transcript_buffer.clone();
    let event_send = send_button.clone();
    let event_cancel = cancel_button.clone();
    let event_project = project_button.clone();
    glib::timeout_add_local(Duration::from_millis(30), move || {
        while let Ok(event) = ui_rx.try_recv() {
            match event {
                UiEvent::WorkspaceReady {
                    workspace,
                    model,
                    missing_api_key,
                } => {
                    event_model.set_text(&format!("Model: {model}"));
                    if missing_api_key {
                        event_status.set_text(
                            "Project ready · API key missing; configure a provider first",
                        );
                    } else {
                        event_status.set_text("Project ready · Ready for a prompt");
                    }
                    event_project
                        .set_tooltip_text(Some(&format!("Project: {}", workspace.display())));
                    event_project.set_sensitive(true);
                }
                UiEvent::PromptStarted => {
                    event_status.set_text("Sending prompt to model…");
                    event_send.set_sensitive(false);
                    event_cancel.set_sensitive(true);
                    event_project.set_sensitive(false);
                }
                UiEvent::PromptFinished { answer, streamed } => {
                    if !streamed && !answer.is_empty() {
                        append_text(&event_buffer, &answer);
                    }
                    append_text(&event_buffer, "\n\n");
                    event_status.set_text("Ready");
                    event_send.set_sensitive(true);
                    event_cancel.set_sensitive(false);
                    event_project.set_sensitive(true);
                }
                UiEvent::PromptCancelled => {
                    append_text(&event_buffer, "\n[Task cancelled]\n\n");
                    event_status.set_text("Task cancelled");
                    event_send.set_sensitive(true);
                    event_cancel.set_sensitive(false);
                    event_project.set_sensitive(true);
                }
                UiEvent::PromptFailed(message) => {
                    append_text(&event_buffer, &format!("\nError: {message}\n\n"));
                    event_status.set_text("Prompt failed");
                    event_send.set_sensitive(true);
                    event_cancel.set_sensitive(false);
                    event_project.set_sensitive(true);
                }
                UiEvent::Status(message) => event_status.set_text(&message),
                UiEvent::Delta(text) => append_text(&event_buffer, &text),
                UiEvent::ToolStart { name } => {
                    event_status.set_text(&format!("Running tool: {name}"));
                    append_text(&event_buffer, &format!("\n[{name} started]\n"));
                }
                UiEvent::ToolEnd { name, ok } => {
                    let state = if ok { "completed" } else { "failed" };
                    event_status.set_text(&format!("Tool {name} {state}"));
                    append_text(&event_buffer, &format!("[{name} {state}]\n"));
                }
                UiEvent::Notice(message) => {
                    event_status.set_text(&message);
                    append_text(&event_buffer, &format!("\n[Info] {message}\n"));
                }
                UiEvent::Error(message) => {
                    event_status.set_text("Project or session error");
                    append_text(&event_buffer, &format!("\n[Error] {message}\n"));
                    event_send.set_sensitive(true);
                    event_cancel.set_sensitive(false);
                    event_project.set_sensitive(true);
                }
                UiEvent::ApprovalRequested {
                    description,
                    key,
                    reply,
                } => show_approval_dialog(&event_window, description, key, reply),
            }
        }
        glib::ControlFlow::Continue
    });

    let close_worker = worker.clone();
    window.connect_close_request(move |_| {
        let _ = close_worker.send(WorkerCommand::Shutdown);
        glib::Propagation::Proceed
    });

    window.present();
    if smoke_test {
        eprintln!("GTK_WINDOW_READY: Dcode desktop window presented");
        let app = application.clone();
        glib::timeout_add_local_once(Duration::from_millis(900), move || app.quit());
    }
}

fn append_text(buffer: &gtk::TextBuffer, text: &str) {
    let mut end = buffer.end_iter();
    buffer.insert(&mut end, text);
}

fn show_approval_dialog(
    window: &gtk::ApplicationWindow,
    description: String,
    key: Option<String>,
    reply: oneshot::Sender<Approval>,
) {
    let dialog = gtk::Dialog::builder()
        .transient_for(window)
        .modal(true)
        .title("Dcode wants to run a tool")
        .build();
    let label = gtk::Label::new(Some(&description));
    label.set_wrap(true);
    label.set_xalign(0.0);
    label.set_selectable(true);
    label.set_margin_start(18);
    label.set_margin_end(18);
    label.set_margin_top(18);
    label.set_margin_bottom(18);
    dialog.content_area().append(&label);
    dialog.add_button("Deny", gtk::ResponseType::Cancel);
    if key.is_some() {
        dialog.add_button("Always allow this command", gtk::ResponseType::Apply);
    }
    dialog.add_button("Allow once", gtk::ResponseType::Accept);
    let reply = Rc::new(RefCell::new(Some(reply)));
    dialog.connect_response(move |dialog, response| {
        let decision = match response {
            gtk::ResponseType::Accept => Approval::Once,
            gtk::ResponseType::Apply => key.clone().map(Approval::Always).unwrap_or(Approval::Deny),
            _ => Approval::Deny,
        };
        if let Some(reply) = reply.borrow_mut().take() {
            let _ = reply.send(decision);
        }
        dialog.close();
    });
    dialog.present();
}
