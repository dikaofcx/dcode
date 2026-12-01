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

const APP_CSS: &str = r#"
* { font-family: Cantarell, Inter, sans-serif; }
window, .app-root, .main-pane { background: #0B0E12; color: #ECEFE8; }
.sidebar { background: #0B0E12; border-right: 1px solid #20262E; }
.brand-mark { background: #B6F36A; color: #0B0E12; border-radius: 16px; font-size: 20px; font-weight: 900; }
.brand-title { color: #ECEFE8; font-size: 20px; font-weight: 800; }
.brand-subtitle, .eyebrow, .muted { color: #A0A9B1; }
.brand-subtitle { font-size: 11px; }
.eyebrow { font-size: 10px; font-weight: 800; letter-spacing: 1.2px; }
.workspace-card, .provider-card { background: #14191F; border: 1px solid #242C35; border-radius: 20px; padding: 15px; }
.workspace-name { color: #ECEFE8; font-size: 14px; font-weight: 700; }
.path-label { color: #A0A9B1; font-size: 11px; }
.provider-model { color: #ECEFE8; font-size: 13px; font-weight: 700; }
.provider-state { color: #A0A9B1; font-size: 11px; }
button { color: #ECEFE8; background: #1D232B; border: 1px solid #303944; border-radius: 14px; padding: 9px 13px; min-height: 38px; transition: background-color 160ms ease, border-color 160ms ease, color 160ms ease; }
button:hover { background: #252D36; border-color: #46515D; }
button:disabled { color: #68717A; background: #171C22; border-color: #252B32; }
button.sidebar-action { background: #1D232B; }
button.new-chat { background: #25351B; color: #B6F36A; border-color: #3E572E; font-weight: 700; }
button.new-chat:hover { background: #304523; }
button.suggested-action { background: #B6F36A; color: #0B0E12; border-color: #B6F36A; font-weight: 800; }
button.suggested-action:hover { background: #C8FA8B; }
button.suggested-action:disabled { background: #46553A; border-color: #46553A; color: #A0A9B1; }
button.flat-action { background: transparent; border-color: transparent; color: #A0A9B1; }
button.flat-action:hover { background: #1D232B; color: #ECEFE8; }
button image { color: inherit; }
.section-separator { background: #20262E; min-height: 1px; }
.main-header { border-bottom: 1px solid #20262E; padding: 18px 28px; }
.page-kicker { color: #B6F36A; font-size: 10px; font-weight: 800; letter-spacing: 1.5px; }
.page-title { color: #ECEFE8; font-size: 17px; font-weight: 700; }
.model-badge { background: #25351B; border: 1px solid #344A28; border-radius: 999px; color: #B6F36A; padding: 7px 12px; font-size: 11px; font-weight: 700; }
.status-row { padding: 10px 28px; color: #A0A9B1; font-size: 12px; }
.status-dot { color: #B6F36A; font-size: 12px; }
.empty-state { padding: 34px; }
.welcome-card { background: #14191F; border: 1px solid #242C35; border-radius: 28px; padding: 26px; }
.welcome-title { color: #ECEFE8; font-size: 25px; font-weight: 800; }
.welcome-copy { color: #A0A9B1; font-size: 13px; line-height: 1.5; }
.setup-card { background: #25351B; border: 1px solid #3C542C; border-radius: 24px; padding: 18px; }
.setup-title { color: #ECEFE8; font-size: 15px; font-weight: 800; }
.setup-copy { color: #C3CEBD; font-size: 12px; line-height: 1.5; }
.suggestion-button { background: #14191F; border: 1px solid #2A323C; border-radius: 16px; color: #ECEFE8; }
.suggestion-button:hover { background: #1D232B; border-color: #B6F36A; }
.transcript { background: transparent; color: #ECEFE8; font-size: 13px; padding: 18px; }
.composer-card { background: #14191F; border: 1px solid #2A323C; border-radius: 22px; padding: 10px; }
.composer-input { background: #1D232B; color: #ECEFE8; border: 1px solid #303944; border-radius: 16px; padding: 8px; }
.composer-hint { color: #A0A9B1; font-size: 11px; }
.dialog-content { background: #0B0E12; color: #ECEFE8; }
.dialog-help { color: #A0A9B1; font-size: 11px; }
.dialog-error { color: #FF9C8D; font-size: 12px; }
entry, combobox, textview { color: #ECEFE8; }
entry { background: #1D232B; border: 1px solid #303944; border-radius: 12px; min-height: 34px; padding: 5px 9px; }
scrolledwindow, viewport { background: transparent; }
"#;

pub fn run(smoke_test: bool) {
    let application = gtk::Application::builder()
        .application_id("dev.dcode.desktop")
        .build();
    application.connect_activate(move |application| build_window(application, smoke_test));
    let _ = application.run_with_args(&["dcode-desktop"]);
}

fn install_theme() {
    let provider = gtk::CssProvider::new();
    provider.load_from_data(APP_CSS);
    if let Some(display) = gtk::gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

fn build_window(application: &gtk::Application, smoke_test: bool) {
    install_theme();
    let (ui_tx, ui_rx) = mpsc::channel();
    let initial_workspace = std::env::var_os("DCODE_WORKSPACE")
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    let worker = spawn_worker(initial_workspace.clone(), ui_tx);
    let current_workspace = Rc::new(RefCell::new(initial_workspace.clone()));
    let provider_state = Rc::new(RefCell::new(crate::config::ProviderPrefill {
        name: "desktop".into(),
        model: "gpt-4o-mini".into(),
        base_url: "https://api.openai.com/v1".into(),
        protocol: "openai".into(),
        api_key_env: String::new(),
    }));
    let missing_key_state = Rc::new(RefCell::new(false));

    let window = gtk::ApplicationWindow::builder()
        .application(application)
        .title("Dcode")
        .default_width(1240)
        .default_height(820)
        .build();
    window.set_size_request(900, 620);

    let shell = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    shell.add_css_class("app-root");

    let sidebar = gtk::Box::new(gtk::Orientation::Vertical, 14);
    sidebar.add_css_class("sidebar");
    sidebar.set_size_request(258, -1);
    sidebar.set_margin_start(17);
    sidebar.set_margin_end(17);
    sidebar.set_margin_top(20);
    sidebar.set_margin_bottom(18);

    let identity = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    identity.set_valign(gtk::Align::Start);
    let mark = gtk::Label::new(Some("D"));
    mark.add_css_class("brand-mark");
    mark.set_size_request(44, 44);
    mark.set_valign(gtk::Align::Center);
    let brand_text = gtk::Box::new(gtk::Orientation::Vertical, 1);
    let brand = gtk::Label::new(Some("Dcode"));
    brand.set_xalign(0.0);
    brand.add_css_class("brand-title");
    let brand_subtitle = gtk::Label::new(Some("DESKTOP · NATIVE GTK"));
    brand_subtitle.set_xalign(0.0);
    brand_subtitle.add_css_class("brand-subtitle");
    brand_text.append(&brand);
    brand_text.append(&brand_subtitle);
    identity.append(&mark);
    identity.append(&brand_text);
    sidebar.append(&identity);

    let new_chat_button = icon_button("list-add-symbolic", "New chat");
    new_chat_button.add_css_class("new-chat");
    sidebar.append(&new_chat_button);
    let project_button = icon_button("folder-open-symbolic", "Open project");
    project_button.add_css_class("sidebar-action");
    sidebar.append(&project_button);

    sidebar.append(&section_label("WORKSPACE"));
    let workspace_card = gtk::Box::new(gtk::Orientation::Vertical, 7);
    workspace_card.add_css_class("workspace-card");
    let workspace_name = gtk::Label::new(Some(&project_name(&initial_workspace)));
    workspace_name.set_xalign(0.0);
    workspace_name.set_wrap(true);
    workspace_name.add_css_class("workspace-name");
    let workspace_path = gtk::Label::new(Some(&initial_workspace.display().to_string()));
    workspace_path.set_xalign(0.0);
    workspace_path.set_wrap(true);
    workspace_path.add_css_class("path-label");
    workspace_card.append(&workspace_name);
    workspace_card.append(&workspace_path);
    sidebar.append(&workspace_card);

    let separator = gtk::Separator::new(gtk::Orientation::Horizontal);
    separator.add_css_class("section-separator");
    sidebar.append(&separator);
    sidebar.append(&section_label("MODEL"));
    let provider_card = gtk::Box::new(gtk::Orientation::Vertical, 7);
    provider_card.add_css_class("provider-card");
    let provider_model = gtk::Label::new(Some("Loading provider…"));
    provider_model.set_xalign(0.0);
    provider_model.set_wrap(true);
    provider_model.add_css_class("provider-model");
    let provider_state_label = gtk::Label::new(Some("Reading shared Dcode settings"));
    provider_state_label.set_xalign(0.0);
    provider_state_label.set_wrap(true);
    provider_state_label.add_css_class("provider-state");
    provider_card.append(&provider_model);
    provider_card.append(&provider_state_label);
    sidebar.append(&provider_card);
    let configure_button = icon_button("preferences-system-symbolic", "Configure provider");
    configure_button.add_css_class("flat-action");
    sidebar.append(&configure_button);

    let sidebar_spacer = gtk::Box::new(gtk::Orientation::Vertical, 0);
    sidebar_spacer.set_vexpand(true);
    sidebar.append(&sidebar_spacer);
    let footer_rule = gtk::Separator::new(gtk::Orientation::Horizontal);
    footer_rule.add_css_class("section-separator");
    sidebar.append(&footer_rule);
    let footer = gtk::Label::new(Some(
        "Sessions use the selected project.\nProvider settings stay in your private user config.",
    ));
    footer.set_xalign(0.0);
    footer.set_wrap(true);
    footer.add_css_class("path-label");
    sidebar.append(&footer);

    let main_pane = gtk::Box::new(gtk::Orientation::Vertical, 0);
    main_pane.add_css_class("main-pane");
    main_pane.set_hexpand(true);
    main_pane.set_vexpand(true);

    let header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    header.add_css_class("main-header");
    let header_titles = gtk::Box::new(gtk::Orientation::Vertical, 3);
    let kicker = gtk::Label::new(Some("DCODE / CHAT"));
    kicker.set_xalign(0.0);
    kicker.add_css_class("page-kicker");
    let page_title = gtk::Label::new(Some("Project workspace"));
    page_title.set_xalign(0.0);
    page_title.add_css_class("page-title");
    header_titles.append(&kicker);
    header_titles.append(&page_title);
    header.append(&header_titles);
    let header_spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    header_spacer.set_hexpand(true);
    header.append(&header_spacer);
    let model_badge = gtk::Label::new(Some("Loading settings…"));
    model_badge.add_css_class("model-badge");
    header.append(&model_badge);
    main_pane.append(&header);

    let status_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    status_row.add_css_class("status-row");
    let activity_spinner = gtk::Spinner::new();
    activity_spinner.set_visible(false);
    let status_dot = gtk::Label::new(Some("●"));
    status_dot.add_css_class("status-dot");
    let status = gtk::Label::new(Some("Opening selected workspace…"));
    status.set_xalign(0.0);
    status.set_hexpand(true);
    status_row.append(&activity_spinner);
    status_row.append(&status_dot);
    status_row.append(&status);
    main_pane.append(&status_row);

    let (empty_state, setup_card, setup_button, suggestions, suggestion_buttons) =
        build_empty_state();
    let transcript = gtk::TextView::new();
    transcript.set_editable(false);
    transcript.set_cursor_visible(false);
    transcript.set_wrap_mode(gtk::WrapMode::WordChar);
    transcript.set_left_margin(16);
    transcript.set_right_margin(16);
    transcript.set_top_margin(16);
    transcript.set_bottom_margin(20);
    transcript.set_hexpand(true);
    transcript.set_vexpand(true);
    transcript.add_css_class("transcript");
    transcript.set_visible(false);
    let transcript_buffer = transcript.buffer();
    let conversation = gtk::Box::new(gtk::Orientation::Vertical, 20);
    conversation.set_margin_start(24);
    conversation.set_margin_end(24);
    conversation.set_margin_top(18);
    conversation.set_margin_bottom(18);
    conversation.set_vexpand(true);
    empty_state.set_vexpand(true);
    conversation.append(&empty_state);
    conversation.append(&transcript);
    let conversation_scroll = gtk::ScrolledWindow::builder()
        .hexpand(true)
        .vexpand(true)
        .child(&conversation)
        .build();
    main_pane.append(&conversation_scroll);

    let composer_outer = gtk::Box::new(gtk::Orientation::Vertical, 0);
    composer_outer.set_margin_start(24);
    composer_outer.set_margin_end(24);
    composer_outer.set_margin_top(8);
    composer_outer.set_margin_bottom(22);
    let composer_card = gtk::Box::new(gtk::Orientation::Vertical, 8);
    composer_card.add_css_class("composer-card");
    let composer = gtk::TextView::new();
    composer.add_css_class("composer-input");
    composer.set_wrap_mode(gtk::WrapMode::WordChar);
    composer.set_left_margin(12);
    composer.set_right_margin(12);
    composer.set_top_margin(9);
    composer.set_bottom_margin(9);
    composer.set_size_request(-1, 82);
    composer.set_hexpand(true);
    composer.set_accepts_tab(false);
    composer.set_tooltip_text(Some("Write a prompt; press Ctrl+Enter to send."));
    let composer_buffer = composer.buffer();
    let composer_scroll = gtk::ScrolledWindow::builder()
        .hexpand(true)
        .min_content_height(82)
        .max_content_height(140)
        .child(&composer)
        .build();
    composer_card.append(&composer_scroll);

    let composer_actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let composer_hint = gtk::Label::new(Some(
        "Ctrl+Enter to send · Sensitive tool actions ask for approval",
    ));
    composer_hint.set_xalign(0.0);
    composer_hint.set_hexpand(true);
    composer_hint.add_css_class("composer-hint");
    let cancel_button = icon_button("process-stop-symbolic", "Cancel");
    cancel_button.set_sensitive(false);
    let send_button = gtk::Button::with_label("Send");
    send_button.add_css_class("suggested-action");
    send_button.set_sensitive(false);
    composer_actions.append(&composer_hint);
    composer_actions.append(&cancel_button);
    composer_actions.append(&send_button);
    composer_card.append(&composer_actions);
    composer_outer.append(&composer_card);
    main_pane.append(&composer_outer);

    shell.append(&sidebar);
    shell.append(&main_pane);
    window.set_child(Some(&shell));

    let config_parent = window.clone();
    let config_state = provider_state.clone();
    let config_workspace = current_workspace.clone();
    let config_worker = worker.clone();
    let config_status = status.clone();
    let config_send = send_button.clone();
    let config_project = project_button.clone();
    let config_new_chat = new_chat_button.clone();
    let config_sidebar_button = configure_button.clone();
    let config_setup_button = setup_button.clone();
    let open_provider = Rc::new(move || {
        show_provider_dialog(
            &config_parent,
            config_state.clone(),
            config_workspace.clone(),
            config_worker.clone(),
            config_status.clone(),
            config_send.clone(),
            config_project.clone(),
            config_new_chat.clone(),
            config_sidebar_button.clone(),
            config_setup_button.clone(),
        )
    });
    let open_provider_sidebar = open_provider.clone();
    configure_button.connect_clicked(move |_| open_provider_sidebar());
    let open_provider_empty = open_provider.clone();
    setup_button.connect_clicked(move |_| open_provider_empty());

    let choose_window = window.clone();
    let choose_status = status.clone();
    let choose_worker = worker.clone();
    let choose_spinner = activity_spinner.clone();
    let choose_send = send_button.clone();
    let choose_new_chat = new_chat_button.clone();
    let choose_configure = configure_button.clone();
    let choose_setup_button = setup_button.clone();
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
        let response_spinner = choose_spinner.clone();
        let response_send = choose_send.clone();
        let response_new_chat = choose_new_chat.clone();
        let response_configure = choose_configure.clone();
        let response_setup = choose_setup_button.clone();
        chooser.connect_response(move |dialog, response| {
            if response == gtk::ResponseType::Accept {
                if let Some(path) = dialog.file().and_then(|file| file.path()) {
                    response_status.set_text("Opening selected project…");
                    response_spinner.set_visible(true);
                    response_spinner.start();
                    response_send.set_sensitive(false);
                    response_new_chat.set_sensitive(false);
                    response_configure.set_sensitive(false);
                    response_setup.set_sensitive(false);
                    let _ = response_worker.send(WorkerCommand::SwitchWorkspace(path));
                }
            }
            dialog.destroy();
        });
        chooser.show();
    });

    let new_workspace = current_workspace.clone();
    let new_worker = worker.clone();
    let new_status = status.clone();
    let new_spinner = activity_spinner.clone();
    let new_send = send_button.clone();
    let new_project = project_button.clone();
    let new_configure = configure_button.clone();
    let new_setup_button = setup_button.clone();
    let new_transcript = transcript.clone();
    let new_transcript_buffer = transcript_buffer.clone();
    let new_empty = empty_state.clone();
    let new_setup_card = setup_card.clone();
    let new_suggestions = suggestions.clone();
    let new_missing_key = missing_key_state.clone();
    let new_chat_ref = new_chat_button.clone();
    new_chat_button.connect_clicked(move |_| {
        new_transcript_buffer.set_text("");
        new_transcript.set_visible(false);
        new_empty.set_visible(true);
        new_setup_card.set_visible(*new_missing_key.borrow());
        new_suggestions.set_visible(!*new_missing_key.borrow());
        new_status.set_text("Starting a fresh chat in this project…");
        new_spinner.set_visible(true);
        new_spinner.start();
        new_send.set_sensitive(false);
        new_project.set_sensitive(false);
        new_configure.set_sensitive(false);
        new_setup_button.set_sensitive(false);
        new_chat_ref.set_sensitive(false);
        let path = new_workspace.borrow().clone();
        let _ = new_worker.send(WorkerCommand::NewChat(path));
    });

    let send_buffer = composer_buffer.clone();
    let send_transcript = transcript_buffer.clone();
    let send_transcript_view = transcript.clone();
    let send_empty = empty_state.clone();
    let send_status = status.clone();
    let send_spinner = activity_spinner.clone();
    let send_cancel = cancel_button.clone();
    let send_project = project_button.clone();
    let send_new_chat = new_chat_button.clone();
    let send_configure = configure_button.clone();
    let send_setup_button = setup_button.clone();
    let send_suggestions = suggestion_buttons
        .iter()
        .map(|button| button.clone())
        .collect::<Vec<_>>();
    let send_worker = worker.clone();
    let send_button_ref = send_button.clone();
    send_button.connect_clicked(move |_| {
        submit_prompt(
            &send_buffer,
            &send_transcript,
            &send_transcript_view,
            &send_empty,
            &send_status,
            &send_spinner,
            &send_button_ref,
            &send_cancel,
            &send_project,
            &send_new_chat,
            &send_configure,
            &send_setup_button,
            &send_suggestions,
            &send_worker,
        );
    });

    let key_send_buffer = composer_buffer.clone();
    let key_transcript = transcript_buffer.clone();
    let key_transcript_view = transcript.clone();
    let key_empty = empty_state.clone();
    let key_status = status.clone();
    let key_spinner = activity_spinner.clone();
    let key_send = send_button.clone();
    let key_cancel = cancel_button.clone();
    let key_project = project_button.clone();
    let key_new_chat = new_chat_button.clone();
    let key_configure = configure_button.clone();
    let key_setup = setup_button.clone();
    let key_suggestions = suggestion_buttons
        .iter()
        .map(|button| button.clone())
        .collect::<Vec<_>>();
    let key_worker = worker.clone();
    let key_controller = gtk::EventControllerKey::new();
    key_controller.connect_key_pressed(move |_, key, _, modifiers| {
        if modifiers.contains(gtk::gdk::ModifierType::CONTROL_MASK)
            && (key == gtk::gdk::Key::Return || key == gtk::gdk::Key::KP_Enter)
        {
            submit_prompt(
                &key_send_buffer,
                &key_transcript,
                &key_transcript_view,
                &key_empty,
                &key_status,
                &key_spinner,
                &key_send,
                &key_cancel,
                &key_project,
                &key_new_chat,
                &key_configure,
                &key_setup,
                &key_suggestions,
                &key_worker,
            );
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    composer.add_controller(key_controller);

    let cancel_worker = worker.clone();
    let cancel_status = status.clone();
    let cancel_button_ref = cancel_button.clone();
    cancel_button.connect_clicked(move |_| {
        if cancel_worker.send(WorkerCommand::Cancel).is_ok() {
            cancel_status.set_text("Cancelling current task…");
            cancel_button_ref.set_sensitive(false);
        }
    });

    let suggestion_buffer = composer_buffer.clone();
    for (button, prompt) in suggestion_buttons.iter().zip([
        "Summarize this project and show me its main components.",
        "Find one likely bug in this project and explain how to verify it.",
    ]) {
        let buffer = suggestion_buffer.clone();
        let prompt = prompt.to_owned();
        let composer_view = composer.clone();
        button.connect_clicked(move |_| {
            buffer.set_text(&prompt);
            composer_view.grab_focus();
        });
    }

    let event_window = window.clone();
    let event_status = status.clone();
    let event_model = model_badge.clone();
    let event_buffer = transcript_buffer.clone();
    let event_transcript = transcript.clone();
    let event_scroll = conversation_scroll.clone();
    let event_empty = empty_state.clone();
    let event_setup_card = setup_card.clone();
    let event_suggestions = suggestions.clone();
    let event_suggestion_buttons = suggestion_buttons
        .iter()
        .map(|button| button.clone())
        .collect::<Vec<_>>();
    let event_send = send_button.clone();
    let event_cancel = cancel_button.clone();
    let event_project = project_button.clone();
    let event_new_chat = new_chat_button.clone();
    let event_configure = configure_button.clone();
    let event_setup_button = setup_button.clone();
    let event_workspace = current_workspace.clone();
    let event_provider = provider_state.clone();
    let event_missing_key = missing_key_state.clone();
    let event_workspace_name = workspace_name.clone();
    let event_workspace_path = workspace_path.clone();
    let event_provider_model = provider_model.clone();
    let event_provider_state = provider_state_label.clone();
    let event_spinner = activity_spinner.clone();
    glib::timeout_add_local(Duration::from_millis(30), move || {
        let event_adjustment = event_scroll.vadjustment();
        let should_follow_transcript = transcript_is_near_bottom(&event_adjustment);
        let previous_upper = event_adjustment.upper();
        let mut transcript_changed = false;
        while let Ok(event) = ui_rx.try_recv() {
            match event {
                UiEvent::WorkspaceReady {
                    workspace,
                    model,
                    provider_name,
                    base_url,
                    protocol,
                    api_key_env,
                    missing_api_key,
                } => {
                    *event_workspace.borrow_mut() = workspace.clone();
                    *event_provider.borrow_mut() = crate::config::ProviderPrefill {
                        name: provider_name,
                        model: model.clone(),
                        base_url: base_url.clone(),
                        protocol: protocol.clone(),
                        api_key_env,
                    };
                    *event_missing_key.borrow_mut() = missing_api_key;
                    event_workspace_name.set_text(&project_name(&workspace));
                    event_workspace_path.set_text(&workspace.display().to_string());
                    event_model.set_text(&format!("{}  ·  {}", protocol.to_uppercase(), model));
                    event_provider_model.set_text(&model);
                    if missing_api_key {
                        event_status.set_text(
                            "Provider key missing · add a key or environment variable to continue",
                        );
                        event_provider_state
                            .set_text("Setup needed · stored in your private user config");
                    } else {
                        event_status.set_text("Settings loaded · ready for a prompt");
                        event_provider_state.set_text("Settings available to CLI and desktop");
                    }
                    event_project
                        .set_tooltip_text(Some(&format!("Project: {}", workspace.display())));
                    event_buffer.set_text("");
                    event_scroll
                        .vadjustment()
                        .set_value(event_scroll.vadjustment().lower());
                    event_transcript.set_visible(false);
                    event_empty.set_visible(true);
                    event_setup_card.set_visible(missing_api_key);
                    event_suggestions.set_visible(!missing_api_key);
                    for button in &event_suggestion_buttons {
                        button.set_sensitive(true);
                    }
                    event_send.set_label("Send");
                    event_send.set_sensitive(!missing_api_key);
                    event_cancel.set_sensitive(false);
                    event_project.set_sensitive(true);
                    event_new_chat.set_sensitive(true);
                    event_configure.set_sensitive(true);
                    event_setup_button.set_sensitive(true);
                    event_spinner.stop();
                    event_spinner.set_visible(false);
                }
                UiEvent::PromptStarted => {
                    event_status.set_text("Sending prompt to model…");
                    event_send.set_sensitive(false);
                    event_cancel.set_sensitive(true);
                    event_project.set_sensitive(false);
                    event_new_chat.set_sensitive(false);
                    event_configure.set_sensitive(false);
                    event_setup_button.set_sensitive(false);
                    event_spinner.set_visible(true);
                    event_spinner.start();
                }
                UiEvent::PromptFinished { answer, streamed } => {
                    if !streamed && !answer.is_empty() {
                        append_event_text(&event_buffer, &answer, &mut transcript_changed);
                    }
                    append_event_text(&event_buffer, "\n\n", &mut transcript_changed);
                    event_status.set_text("Response complete · ready for another prompt");
                    event_send.set_label("Send");
                    event_send.set_sensitive(send_enabled(true, *event_missing_key.borrow()));
                    event_cancel.set_sensitive(false);
                    event_project.set_sensitive(true);
                    event_new_chat.set_sensitive(true);
                    event_configure.set_sensitive(true);
                    event_setup_button.set_sensitive(true);
                    for button in &event_suggestion_buttons {
                        button.set_sensitive(true);
                    }
                    event_spinner.stop();
                    event_spinner.set_visible(false);
                }
                UiEvent::PromptCancelled => {
                    append_event_text(
                        &event_buffer,
                        "\n[Task cancelled]\n\n",
                        &mut transcript_changed,
                    );
                    event_status.set_text("Task cancelled · ready for another prompt");
                    event_send.set_label("Send");
                    event_send.set_sensitive(send_enabled(true, *event_missing_key.borrow()));
                    event_cancel.set_sensitive(false);
                    event_project.set_sensitive(true);
                    event_new_chat.set_sensitive(true);
                    event_configure.set_sensitive(true);
                    event_setup_button.set_sensitive(true);
                    for button in &event_suggestion_buttons {
                        button.set_sensitive(true);
                    }
                    event_spinner.stop();
                    event_spinner.set_visible(false);
                }
                UiEvent::PromptFailed(message) => {
                    append_event_text(
                        &event_buffer,
                        &format!("\nError: {message}\n\n"),
                        &mut transcript_changed,
                    );
                    event_status.set_text("Prompt failed · review the error and retry");
                    event_send.set_label("Send");
                    event_send.set_sensitive(send_enabled(true, *event_missing_key.borrow()));
                    event_cancel.set_sensitive(false);
                    event_project.set_sensitive(true);
                    event_new_chat.set_sensitive(true);
                    event_configure.set_sensitive(true);
                    event_setup_button.set_sensitive(true);
                    for button in &event_suggestion_buttons {
                        button.set_sensitive(true);
                    }
                    event_spinner.stop();
                    event_spinner.set_visible(false);
                }
                UiEvent::Status(message) => event_status.set_text(&message),
                UiEvent::Delta(text) => {
                    append_event_text(&event_buffer, &text, &mut transcript_changed)
                }
                UiEvent::ToolStart { name } => {
                    event_status.set_text(&format!("Running tool · {name}"));
                    append_event_text(
                        &event_buffer,
                        &format!("\n  ↳ {name} started\n"),
                        &mut transcript_changed,
                    );
                }
                UiEvent::ToolEnd { name, ok } => {
                    let state = if ok { "completed" } else { "failed" };
                    event_status.set_text(&format!("Tool {name} {state}"));
                    append_event_text(
                        &event_buffer,
                        &format!("  ↳ {name} {state}\n"),
                        &mut transcript_changed,
                    );
                }
                UiEvent::Notice(message) => {
                    event_status.set_text(&message);
                    append_event_text(
                        &event_buffer,
                        &format!("\n[Info] {message}\n"),
                        &mut transcript_changed,
                    );
                }
                UiEvent::Error {
                    message,
                    session_available,
                } => {
                    event_status.set_text("Workspace or session error");
                    event_transcript.set_visible(true);
                    event_empty.set_visible(false);
                    append_event_text(
                        &event_buffer,
                        &format!("\n[Error] {message}\n"),
                        &mut transcript_changed,
                    );
                    event_send.set_sensitive(send_enabled(
                        session_available,
                        *event_missing_key.borrow(),
                    ));
                    event_cancel.set_sensitive(false);
                    event_project.set_sensitive(true);
                    event_new_chat.set_sensitive(true);
                    event_configure.set_sensitive(true);
                    event_setup_button.set_sensitive(true);
                    event_spinner.stop();
                    event_spinner.set_visible(false);
                }
                UiEvent::ApprovalRequested {
                    description,
                    key,
                    reply,
                } => show_approval_dialog(&event_window, description, key, reply),
            }
        }
        finish_transcript_update(
            &event_adjustment,
            should_follow_transcript,
            previous_upper,
            transcript_changed,
        );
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
        glib::timeout_add_local_once(Duration::from_millis(1_900), move || app.quit());
    }
}

fn build_empty_state() -> (gtk::Box, gtk::Box, gtk::Button, gtk::Box, Vec<gtk::Button>) {
    let empty_state = gtk::Box::new(gtk::Orientation::Vertical, 20);
    empty_state.add_css_class("empty-state");
    empty_state.set_halign(gtk::Align::Center);
    empty_state.set_valign(gtk::Align::Center);
    empty_state.set_hexpand(true);

    let welcome = gtk::Box::new(gtk::Orientation::Vertical, 13);
    welcome.add_css_class("welcome-card");
    welcome.set_size_request(560, -1);
    let logo = gtk::Label::new(Some("D"));
    logo.add_css_class("brand-mark");
    logo.set_size_request(50, 50);
    logo.set_halign(gtk::Align::Start);
    logo.set_valign(gtk::Align::Center);
    let title = gtk::Label::new(Some("What would you like to build?"));
    title.set_xalign(0.0);
    title.set_wrap(true);
    title.add_css_class("welcome-title");
    let body = gtk::Label::new(Some("Dcode works in the project folder you choose. It can inspect code, explain a repository, and help make changes; sensitive tool actions ask before they run."));
    body.set_xalign(0.0);
    body.set_wrap(true);
    body.add_css_class("welcome-copy");
    welcome.append(&logo);
    welcome.append(&title);
    welcome.append(&body);

    let setup_card = gtk::Box::new(gtk::Orientation::Vertical, 10);
    setup_card.add_css_class("setup-card");
    let setup_title = gtk::Label::new(Some("Connect a model provider"));
    setup_title.set_xalign(0.0);
    setup_title.add_css_class("setup-title");
    let setup_copy = gtk::Label::new(Some("Add an API key, point to a local Ollama server, or choose an environment variable. These settings are saved to your private Dcode user config—not to the project."));
    setup_copy.set_xalign(0.0);
    setup_copy.set_wrap(true);
    setup_copy.add_css_class("setup-copy");
    let setup_button = icon_button("preferences-system-symbolic", "Configure provider");
    setup_button.add_css_class("suggested-action");
    setup_card.append(&setup_title);
    setup_card.append(&setup_copy);
    setup_card.append(&setup_button);

    let suggestions = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    suggestions.set_halign(gtk::Align::Start);
    let summarize = gtk::Button::with_label("Summarize project");
    summarize.add_css_class("suggestion-button");
    let inspect = gtk::Button::with_label("Look for a bug");
    inspect.add_css_class("suggestion-button");
    suggestions.append(&summarize);
    suggestions.append(&inspect);

    empty_state.append(&welcome);
    empty_state.append(&setup_card);
    empty_state.append(&suggestions);
    (
        empty_state,
        setup_card,
        setup_button,
        suggestions,
        vec![summarize, inspect],
    )
}

fn show_provider_dialog(
    parent: &gtk::ApplicationWindow,
    provider_state: Rc<RefCell<crate::config::ProviderPrefill>>,
    current_workspace: Rc<RefCell<PathBuf>>,
    worker: tokio::sync::mpsc::UnboundedSender<WorkerCommand>,
    status: gtk::Label,
    send_button: gtk::Button,
    project_button: gtk::Button,
    new_chat_button: gtk::Button,
    configure_button: gtk::Button,
    setup_button: gtk::Button,
) {
    let prefill = provider_state.borrow().clone();
    let dialog = gtk::Dialog::builder()
        .transient_for(parent)
        .modal(true)
        .title("Provider settings")
        .default_width(560)
        .build();
    dialog.add_button("Cancel", gtk::ResponseType::Cancel);
    dialog.add_button("Save settings", gtk::ResponseType::Accept);
    dialog.set_default_response(gtk::ResponseType::Accept);

    let content = dialog.content_area();
    content.add_css_class("dialog-content");
    content.set_spacing(10);
    content.set_margin_start(22);
    content.set_margin_end(22);
    content.set_margin_top(18);
    content.set_margin_bottom(18);
    let heading = gtk::Label::new(Some("Use the same provider config in desktop and CLI"));
    heading.set_xalign(0.0);
    heading.add_css_class("setup-title");
    let help = gtk::Label::new(Some("Saved in your Dcode user config with private file permissions. The API-key field is never prefilled; leave it blank to keep the existing credential."));
    help.set_xalign(0.0);
    help.set_wrap(true);
    help.add_css_class("dialog-help");
    content.append(&heading);
    content.append(&help);

    let form = gtk::Grid::new();
    form.set_row_spacing(10);
    form.set_column_spacing(14);
    let protocol = gtk::ComboBoxText::new();
    protocol.append(Some("openai"), "OpenAI-compatible");
    protocol.append(Some("anthropic"), "Anthropic");
    protocol.append(Some("google"), "Google");
    protocol.append(Some("ollama"), "Ollama (local)");
    let active_protocol =
        if ["openai", "anthropic", "google", "ollama"].contains(&prefill.protocol.as_str()) {
            prefill.protocol.as_str()
        } else {
            "openai"
        };
    protocol.set_active_id(Some(active_protocol));

    let model = gtk::Entry::new();
    model.set_text(&prefill.model);
    model.set_placeholder_text(Some("e.g. gpt-4o-mini or qwen2.5-coder:7b"));
    let base_url = gtk::Entry::new();
    base_url.set_text(&prefill.base_url);
    base_url.set_placeholder_text(Some("Endpoint URL; blank uses the protocol default"));
    let api_key = gtk::Entry::new();
    api_key.set_visibility(false);
    api_key.set_placeholder_text(Some("Leave blank to keep the current key"));
    let api_key_env = gtk::Entry::new();
    api_key_env.set_text(&prefill.api_key_env);
    api_key_env.set_placeholder_text(Some("Optional, e.g. OPENAI_API_KEY"));

    let url_for_protocol = base_url.clone();
    protocol.connect_changed(move |combo| {
        let selected = combo
            .active_id()
            .map(|value| value.to_string())
            .unwrap_or_default();
        let current = url_for_protocol.text().to_string();
        if current.trim().is_empty() || is_default_provider_url(&current) {
            url_for_protocol.set_text(default_provider_url(&selected));
        }
    });

    add_form_row(&form, 0, "Protocol", &protocol);
    add_form_row(&form, 1, "Model", &model);
    add_form_row(&form, 2, "Base URL", &base_url);
    add_form_row(&form, 3, "API key", &api_key);
    add_form_row(&form, 4, "Key environment variable", &api_key_env);
    content.append(&form);
    let error_label = gtk::Label::new(None);
    error_label.set_xalign(0.0);
    error_label.set_wrap(true);
    error_label.add_css_class("dialog-error");
    content.append(&error_label);

    let workspace = current_workspace.borrow().clone();
    let provider_name = prefill.name.clone();
    dialog.connect_response(move |dialog, response| {
        if response != gtk::ResponseType::Accept {
            dialog.close();
            return;
        }
        let protocol_value = protocol
            .active_id()
            .map(|value| value.to_string())
            .unwrap_or_else(|| "openai".into());
        let api_key_value = api_key.text().to_string();
        let api_key_env_value = api_key_env.text().to_string();
        match crate::config::save_provider_settings(
            &provider_name,
            &protocol_value,
            &model.text(),
            &base_url.text(),
            &api_key_value,
            &api_key_env_value,
        ) {
            Ok(_) => {
                api_key.set_text("");
                status
                    .set_text("Provider saved · reopening this project with the updated settings…");
                send_button.set_sensitive(false);
                project_button.set_sensitive(false);
                new_chat_button.set_sensitive(false);
                configure_button.set_sensitive(false);
                setup_button.set_sensitive(false);
                let _ = worker.send(WorkerCommand::SwitchWorkspace(workspace.clone()));
                dialog.close();
            }
            Err(error) => error_label.set_text(&error.to_string()),
        }
    });
    dialog.present();
}

fn add_form_row(form: &gtk::Grid, row: i32, label: &str, input: &impl IsA<gtk::Widget>) {
    let label_widget = gtk::Label::new(Some(label));
    label_widget.set_xalign(0.0);
    label_widget.add_css_class("muted");
    form.attach(&label_widget, 0, row, 1, 1);
    form.attach(input, 1, row, 1, 1);
}

fn default_provider_url(protocol: &str) -> &'static str {
    match protocol {
        "anthropic" => "https://api.anthropic.com/v1",
        "google" => "https://generativelanguage.googleapis.com/v1beta",
        "ollama" => "http://localhost:11434",
        _ => "https://api.openai.com/v1",
    }
}

fn is_default_provider_url(url: &str) -> bool {
    ["openai", "anthropic", "google", "ollama"]
        .iter()
        .any(|protocol| default_provider_url(protocol) == url)
}

fn send_enabled(session_available: bool, missing_api_key: bool) -> bool {
    session_available && !missing_api_key
}

fn submit_prompt(
    composer: &gtk::TextBuffer,
    transcript: &gtk::TextBuffer,
    transcript_view: &gtk::TextView,
    empty_state: &gtk::Box,
    status: &gtk::Label,
    spinner: &gtk::Spinner,
    send_button: &gtk::Button,
    cancel_button: &gtk::Button,
    project_button: &gtk::Button,
    new_chat_button: &gtk::Button,
    configure_button: &gtk::Button,
    setup_button: &gtk::Button,
    suggestion_buttons: &[gtk::Button],
    worker: &tokio::sync::mpsc::UnboundedSender<WorkerCommand>,
) {
    if !send_button.is_sensitive() {
        return;
    }
    let start = composer.start_iter();
    let end = composer.end_iter();
    let prompt = composer.text(&start, &end, false).trim().to_owned();
    if prompt.is_empty() {
        return;
    }
    composer.set_text("");
    empty_state.set_visible(false);
    transcript_view.set_visible(true);
    append_text(transcript, &format!("You\n{prompt}\n\nDcode\n"));
    status.set_text("Sending prompt to model…");
    spinner.set_visible(true);
    spinner.start();
    send_button.set_sensitive(false);
    cancel_button.set_sensitive(true);
    project_button.set_sensitive(false);
    new_chat_button.set_sensitive(false);
    configure_button.set_sensitive(false);
    setup_button.set_sensitive(false);
    for button in suggestion_buttons {
        button.set_sensitive(false);
    }
    if worker.send(WorkerCommand::Prompt(prompt)).is_err() {
        status.set_text("The Dcode session worker stopped.");
        send_button.set_sensitive(true);
        cancel_button.set_sensitive(false);
        project_button.set_sensitive(true);
        new_chat_button.set_sensitive(true);
        configure_button.set_sensitive(true);
        setup_button.set_sensitive(true);
        for button in suggestion_buttons {
            button.set_sensitive(true);
        }
        spinner.stop();
        spinner.set_visible(false);
    }
}

fn icon_button(icon_name: &str, label: &str) -> gtk::Button {
    let button = gtk::Button::new();
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 9);
    let icon = gtk::Image::from_icon_name(icon_name);
    let text = gtk::Label::new(Some(label));
    row.append(&icon);
    row.append(&text);
    button.set_child(Some(&row));
    button
}

fn section_label(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    label.add_css_class("eyebrow");
    label
}

fn project_name(path: &std::path::Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| path.display().to_string())
}

fn append_text(buffer: &gtk::TextBuffer, text: &str) {
    let mut end = buffer.end_iter();
    buffer.insert(&mut end, text);
}

const TRANSCRIPT_FOLLOW_THRESHOLD_PIXELS: f64 = 32.0;

fn transcript_is_near_bottom(adjustment: &gtk::Adjustment) -> bool {
    let bottom = (adjustment.upper() - adjustment.page_size()).max(adjustment.lower());
    bottom - adjustment.value() <= TRANSCRIPT_FOLLOW_THRESHOLD_PIXELS
}

fn append_event_text(buffer: &gtk::TextBuffer, text: &str, changed: &mut bool) {
    if !text.is_empty() {
        append_text(buffer, text);
        *changed = true;
    }
}

fn finish_transcript_update(
    adjustment: &gtk::Adjustment,
    should_follow: bool,
    previous_upper: f64,
    changed: bool,
) {
    if should_follow && changed {
        schedule_transcript_follow(adjustment.clone(), adjustment.value(), previous_upper, 4);
    }
}

fn schedule_transcript_follow(
    adjustment: gtk::Adjustment,
    expected_value: f64,
    previous_upper: f64,
    attempts_remaining: u8,
) {
    glib::timeout_add_local_once(Duration::from_millis(16), move || {
        if (adjustment.value() - expected_value).abs() > TRANSCRIPT_FOLLOW_THRESHOLD_PIXELS {
            return;
        }
        let upper = adjustment.upper();
        if upper > previous_upper + 1.0 || attempts_remaining == 0 {
            let bottom = (upper - adjustment.page_size()).max(adjustment.lower());
            adjustment.set_value(bottom);
        }
        if attempts_remaining > 0 {
            schedule_transcript_follow(
                adjustment.clone(),
                adjustment.value(),
                upper,
                attempts_remaining - 1,
            );
        }
    });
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

#[cfg(test)]
mod tests {
    use super::gtk;
    use super::{
        append_event_text, default_provider_url, finish_transcript_update, is_default_provider_url,
        project_name, send_enabled, transcript_is_near_bottom, APP_CSS,
    };
    use gtk::prelude::*;
    use std::path::Path;

    #[test]
    fn transcript_follows_streamed_output_but_preserves_manual_scroll() {
        if let Err(error) = gtk::init() {
            assert!(
                std::env::var_os("DCODE_REQUIRE_GTK_TESTS").is_none(),
                "GTK display is required for the transcript scroll test: {error}"
            );
            return;
        }
        let transcript = gtk::TextView::new();
        let buffer = transcript.buffer();
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_child(Some(&transcript));
        let window = gtk::Window::new();
        window.set_default_size(360, 160);
        window.set_child(Some(&scroll));
        window.present();

        let context = gtk::glib::MainContext::default();
        for _ in 0..10 {
            while context.pending() {
                context.iteration(false);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        let adjustment = scroll.vadjustment();
        let should_follow = transcript_is_near_bottom(&adjustment);
        let previous_upper = adjustment.upper();
        let mut changed = false;
        append_event_text(&buffer, &"streamed line\n".repeat(200), &mut changed);
        finish_transcript_update(&adjustment, should_follow, previous_upper, changed);
        for _ in 0..20 {
            while context.pending() {
                context.iteration(false);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        let bottom = (adjustment.upper() - adjustment.page_size()).max(adjustment.lower());
        assert!(
            bottom > 0.0,
            "test content should exceed the visible viewport"
        );
        assert!(
            adjustment.value() >= bottom - 1.0,
            "new streamed output should remain visible when the user was at the end; value={} bottom={bottom}",
            adjustment.value()
        );

        adjustment.set_value(adjustment.lower());
        for _ in 0..10 {
            while context.pending() {
                context.iteration(false);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let should_follow = transcript_is_near_bottom(&adjustment);
        assert!(
            !should_follow,
            "manual scroll-up should disable auto-follow"
        );
        let mut changed = false;
        let previous_upper = adjustment.upper();
        append_event_text(&buffer, &"more streamed output\n".repeat(50), &mut changed);
        finish_transcript_update(&adjustment, should_follow, previous_upper, changed);
        for _ in 0..10 {
            while context.pending() {
                context.iteration(false);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(
            adjustment.value() <= adjustment.lower() + 1.0,
            "streaming should not pull a reader away from older transcript text"
        );
        window.close();
    }

    #[test]
    fn desktop_theme_reuses_android_dark_palette_and_rounding_direction() {
        for token in ["#0B0E12", "#14191F", "#1D232B", "#B6F36A", "#ECEFE8"] {
            assert!(
                APP_CSS.contains(token),
                "missing Android theme token {token}"
            );
        }
        assert!(APP_CSS.contains("border-radius: 28px"));
        assert!(APP_CSS.contains("letter-spacing: 1.2px"));
    }

    #[test]
    fn provider_defaults_match_the_supported_protocols() {
        assert_eq!(default_provider_url("openai"), "https://api.openai.com/v1");
        assert_eq!(
            default_provider_url("anthropic"),
            "https://api.anthropic.com/v1"
        );
        assert_eq!(
            default_provider_url("google"),
            "https://generativelanguage.googleapis.com/v1beta"
        );
        assert_eq!(default_provider_url("ollama"), "http://localhost:11434");
        assert!(is_default_provider_url("http://localhost:11434"));
        assert!(!is_default_provider_url("http://127.0.0.1:8080/custom"));
    }

    #[test]
    fn project_title_uses_folder_name_without_a_fake_workspace_label() {
        assert_eq!(project_name(Path::new("/tmp/my-project")), "my-project");
    }

    #[test]
    fn failed_workspace_switch_keeps_send_available_only_for_a_ready_prior_session() {
        assert!(!send_enabled(false, false));
        assert!(send_enabled(true, false));
        assert!(!send_enabled(true, true));
    }
}
