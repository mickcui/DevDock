#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![recursion_limit = "256"]

#[cfg(not(target_os = "windows"))]
compile_error!("DevDock only supports Windows");

use std::os::windows::process::CommandExt;
use std::{
    collections::HashSet,
    ffi::OsStr,
    process::Command,
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use gpui::{prelude::FluentBuilder as _, *};
use gpui_component::{
    ActiveTheme, PixelsExt, Root, Selectable, StyledExt, Theme, ThemeMode,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputEvent, InputState},
    scroll::{ScrollableElement, Scrollbar, ScrollbarShow},
    select::{Select, SelectState},
    v_flex,
};
use serde::Deserialize;

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Images,
    Containers,
    Settings,
}

#[derive(Clone)]
struct ImageRow {
    repository: String,
    tag: String,
    id: String,
    created_at: String,
    size: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct WslcImage {
    repository: String,
    tag: String,
    id: String,
    created: u64,
    size: u64,
}

#[derive(Clone)]
struct ContainerRow {
    id: String,
    names: String,
    image: String,
    status: String,
    state: String,
    ports: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct WslcPort {
    binding_address: String,
    container_port: u16,
    host_port: u16,
    protocol: u8,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct WslcContainer {
    id: String,
    name: String,
    image: String,
    state: u8,
    state_changed_at: u64,
    #[serde(default)]
    ports: Vec<WslcPort>,
}

enum Message {
    Images(Result<Vec<ImageRow>, String>),
    Containers(Result<Vec<ContainerRow>, String>),
    Operation(Result<String, String>),
}

#[derive(Clone, Copy, PartialEq)]
enum Dialog {
    Pull,
    Create,
    DeleteImages,
    DeleteContainer,
}

#[derive(Clone)]
enum ListContextMenu {
    Image {
        position: Point<Pixels>,
        name: String,
        id: String,
    },
    Container {
        position: Point<Pixels>,
        name: String,
        id: String,
    },
}

#[derive(Clone, Copy)]
struct ImageColumnResize {
    index: usize,
    start_x: Pixels,
    start_width: f32,
}

#[derive(Clone, Copy)]
struct ContainerColumnResize {
    index: usize,
    start_x: Pixels,
    start_width: f32,
}

struct DevDock {
    page: Page,
    wslc_version: Option<String>,
    images: Vec<ImageRow>,
    containers: Vec<ContainerRow>,
    selected_images: HashSet<String>,
    selected_container: Option<String>,
    images_loading: bool,
    containers_loading: bool,
    operation_running: bool,
    status: String,
    status_error: bool,
    dialog: Option<Dialog>,
    context_menu: Option<ListContextMenu>,
    image_column_widths: [f32; 6],
    image_column_resize: Option<ImageColumnResize>,
    image_horizontal_scroll: ScrollHandle,
    container_column_widths: [f32; 5],
    container_column_resize: Option<ContainerColumnResize>,
    container_horizontal_scroll: ScrollHandle,
    image_name_query: Entity<InputState>,
    image_id_query: Entity<InputState>,
    container_name_query: Entity<InputState>,
    container_image_query: Entity<InputState>,
    pull_image: Entity<InputState>,
    create_image: Entity<SelectState<Vec<String>>>,
    create_image_options: Vec<String>,
    create_name: Entity<InputState>,
    create_ports: Entity<InputState>,
    tx: Sender<Message>,
    rx: Receiver<Message>,
    _subscriptions: Vec<Subscription>,
}

impl DevDock {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let image_name_query = input(window, cx, "镜像名称");
        let image_id_query = input(window, cx, "镜像 ID");
        let container_name_query = input(window, cx, "容器名称");
        let container_image_query = input(window, cx, "镜像名称");
        let pull_image = input(window, cx, "例如 ubuntu:latest");
        let create_image = cx.new(|cx| SelectState::new(Vec::<String>::new(), None, window, cx));
        let create_name = input(window, cx, "容器名称（可选）");
        let create_ports = input(window, cx, "端口映射，例如 8080:80（可选）");
        let inputs = [
            &image_name_query,
            &image_id_query,
            &container_name_query,
            &container_image_query,
            &pull_image,
            &create_name,
            &create_ports,
        ];
        let _subscriptions = inputs
            .into_iter()
            .map(|state| {
                cx.subscribe_in(state, window, |_, _, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                })
            })
            .collect();
        let (tx, rx) = mpsc::channel();
        let mut app = Self {
            page: Page::Images,
            wslc_version: get_wslc_version(),
            images: Vec::new(),
            containers: Vec::new(),
            selected_images: HashSet::new(),
            selected_container: None,
            images_loading: false,
            containers_loading: false,
            operation_running: false,
            status: "就绪".to_owned(),
            status_error: false,
            dialog: None,
            context_menu: None,
            image_column_widths: [30., 240., 90., 100., 130., 280.],
            image_column_resize: None,
            image_horizontal_scroll: ScrollHandle::default(),
            container_column_widths: [190., 160., 210., 230., 280.],
            container_column_resize: None,
            container_horizontal_scroll: ScrollHandle::default(),
            image_name_query,
            image_id_query,
            container_name_query,
            container_image_query,
            pull_image,
            create_image,
            create_image_options: Vec::new(),
            create_name,
            create_ports,
            tx,
            rx,
            _subscriptions,
        };
        if app.wslc_version.is_some() {
            app.refresh_images();
            app.refresh_containers();
        } else {
            app.set_error("未检测到 WSLC，请先安装或更新 Microsoft WSL");
        }
        cx.spawn(async move |this, cx| {
            loop {
                Timer::after(Duration::from_millis(80)).await;
                if this
                    .update(cx, |this, cx| {
                        this.receive_messages();
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        app
    }

    fn set_status(&mut self, message: impl Into<String>) {
        self.status = message.into();
        self.status_error = false;
    }

    fn set_error(&mut self, message: impl Into<String>) {
        self.status = message.into();
        self.status_error = true;
    }

    fn refresh_images(&mut self) {
        if self.images_loading {
            return;
        }
        self.images_loading = true;
        let tx = self.tx.clone();
        thread::spawn(move || {
            let result = wslc_json::<WslcImage>(&["images", "--no-trunc", "--format", "json"])
                .map(|rows| rows.into_iter().map(ImageRow::from).collect());
            let _ = tx.send(Message::Images(result));
        });
    }

    fn refresh_containers(&mut self) {
        if self.containers_loading {
            return;
        }
        self.containers_loading = true;
        let tx = self.tx.clone();
        thread::spawn(move || {
            let result =
                wslc_json::<WslcContainer>(&["ls", "--all", "--no-trunc", "--format", "json"])
                    .map(|rows| rows.into_iter().map(ContainerRow::from).collect());
            let _ = tx.send(Message::Containers(result));
        });
    }

    fn run_operation(&mut self, args: Vec<String>) {
        if self.operation_running {
            return;
        }
        self.operation_running = true;
        self.dialog = None;
        self.set_status(format!("正在执行 wslc {}", args.join(" ")));
        let tx = self.tx.clone();
        thread::spawn(move || {
            let _ = tx.send(Message::Operation(run_wslc_args(args)));
        });
    }

    fn receive_messages(&mut self) {
        while let Ok(message) = self.rx.try_recv() {
            match message {
                Message::Images(result) => {
                    self.images_loading = false;
                    match result {
                        Ok(images) => {
                            self.images = images;
                            self.selected_images
                                .retain(|key| self.images.iter().any(|image| image.key() == *key));
                        }
                        Err(error) => self.set_error(error),
                    }
                }
                Message::Containers(result) => {
                    self.containers_loading = false;
                    match result {
                        Ok(containers) => self.containers = containers,
                        Err(error) => self.set_error(error),
                    }
                }
                Message::Operation(result) => {
                    self.operation_running = false;
                    match result {
                        Ok(output) => self.set_status(if output.is_empty() {
                            "操作完成".to_owned()
                        } else {
                            output
                        }),
                        Err(error) => self.set_error(error),
                    }
                    self.refresh_images();
                    self.refresh_containers();
                }
            }
        }
    }

    fn show_page(&mut self, page: Page, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.page = page;
        cx.notify();
    }

    fn refresh(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        match self.page {
            Page::Images => self.refresh_images(),
            Page::Containers => self.refresh_containers(),
            Page::Settings => self.wslc_version = get_wslc_version(),
        }
        cx.notify();
    }

    fn use_light_theme(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        Theme::change(ThemeMode::Light, Some(window), cx);
        self.set_status("已切换为白色主题");
        cx.notify();
    }

    fn use_dark_theme(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        Theme::change(ThemeMode::Dark, Some(window), cx);
        self.set_status("已切换为黑色主题");
        cx.notify();
    }

    fn open_pull(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog = Some(Dialog::Pull);
        window.focus(&self.pull_image.focus_handle(cx));
        cx.notify();
    }

    fn sync_create_image_options(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let options: Vec<_> = self.images.iter().map(ImageRow::command_target).collect();
        if options == self.create_image_options {
            return;
        }
        let current = self.create_image.read(cx).selected_value().cloned();
        let selected = current
            .filter(|value| options.contains(value))
            .or_else(|| options.first().cloned());
        self.create_image.update(cx, |state, cx| {
            state.set_items(options.clone(), window, cx);
            if let Some(selected) = &selected {
                state.set_selected_value(selected, window, cx);
            }
        });
        self.create_image_options = options;
    }

    fn open_create(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog = Some(Dialog::Create);
        window.focus(&self.create_image.focus_handle(cx));
        cx.notify();
    }

    fn close_dialog(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.dialog = None;
        cx.notify();
    }

    fn submit_pull(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let image = self.pull_image.read(cx).value().trim().to_owned();
        if image.is_empty() {
            self.set_error("请输入镜像名称");
            return;
        }
        self.run_operation(vec!["pull".to_owned(), image]);
        cx.notify();
    }

    fn submit_create(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let image = self
            .create_image
            .read(cx)
            .selected_value()
            .cloned()
            .unwrap_or_default();
        if image.is_empty() {
            self.set_error("请输入镜像名称");
            return;
        }
        let mut args = vec!["run".to_owned(), "--detach".to_owned()];
        push_option(&mut args, "--name", &self.create_name.read(cx).value());
        push_option(&mut args, "--publish", &self.create_ports.read(cx).value());
        args.push(image);
        self.run_operation(args);
        cx.notify();
    }

    fn confirm_delete_images(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let targets: Vec<_> = self
            .images
            .iter()
            .filter(|image| self.selected_images.contains(&image.key()))
            .map(ImageRow::command_target)
            .collect();
        if targets.is_empty() {
            return;
        }
        let mut args = vec!["image".to_owned(), "rm".to_owned()];
        args.extend(targets);
        self.selected_images.clear();
        self.run_operation(args);
        cx.notify();
    }

    fn confirm_delete_container(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.selected_container.clone() {
            self.run_operation(vec!["remove".to_owned(), "--force".to_owned(), id]);
            cx.notify();
        }
    }

    fn operate_container(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(container) = self.selected_container().cloned() else {
            return;
        };
        let command = if container.state.eq_ignore_ascii_case("running") {
            "stop"
        } else {
            "start"
        };
        self.run_operation(vec![command.to_owned(), container.id]);
        cx.notify();
    }

    fn open_shell(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(container) = self.selected_container().cloned() else {
            return;
        };
        if !container.state.eq_ignore_ascii_case("running") {
            self.set_error("只有运行中的容器可以进入 Shell");
            cx.notify();
            return;
        }
        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
        match Command::new(wslc_executable())
            .args(["exec", "--interactive", "--tty", &container.id, "/bin/sh"])
            .creation_flags(CREATE_NEW_CONSOLE)
            .spawn()
        {
            Ok(_) => self.set_status(format!("已打开容器 {} 的 Shell", container.names)),
            Err(error) => self.set_error(format!("无法打开容器 Shell：{error}")),
        }
        cx.notify();
    }

    fn selected_container(&self) -> Option<&ContainerRow> {
        self.selected_container
            .as_ref()
            .and_then(|id| self.containers.iter().find(|container| &container.id == id))
    }

    fn copy_id_button(&self, element_id: String, value: String, cx: &mut Context<Self>) -> Button {
        Button::new(SharedString::from(element_id))
            .ghost()
            .w(px(30.))
            .label("⧉")
            .tooltip("复制完整 ID")
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
                this.set_status("完整 ID 已复制");
                cx.notify();
            }))
    }

    fn menu_copy_button(
        &self,
        id: &'static str,
        label: &'static str,
        value: String,
        message: &'static str,
        cx: &mut Context<Self>,
    ) -> Button {
        Button::new(id)
            .ghost()
            .w_full()
            .label(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
                this.context_menu = None;
                this.set_status(message);
                cx.notify();
            }))
    }

    fn list_context_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.context_menu.clone()?;
        let (position, first, second) = match menu {
            ListContextMenu::Image { position, name, id } => (
                position,
                self.menu_copy_button(
                    "copy-image-name-menu",
                    "复制镜像名称",
                    name,
                    "镜像名称已复制",
                    cx,
                ),
                self.menu_copy_button(
                    "copy-image-id-menu",
                    "复制镜像 ID",
                    id,
                    "镜像 ID 已复制",
                    cx,
                ),
            ),
            ListContextMenu::Container { position, name, id } => (
                position,
                self.menu_copy_button(
                    "copy-container-name-menu",
                    "复制容器名称",
                    name,
                    "容器名称已复制",
                    cx,
                ),
                self.menu_copy_button(
                    "copy-container-id-menu",
                    "复制容器 ID",
                    id,
                    "容器 ID 已复制",
                    cx,
                ),
            ),
        };

        Some(
            v_flex()
                .id("list-context-menu")
                .absolute()
                .left(position.x)
                .top(position.y)
                .w(px(220.))
                .p_1()
                .gap_0p5()
                .rounded(cx.theme().radius)
                .border_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().popover)
                .text_color(cx.theme().popover_foreground)
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.context_menu = None;
                    cx.notify();
                }))
                .child(first)
                .child(second)
                .into_any_element(),
        )
    }

    fn nav_button(
        &self,
        id: &'static str,
        label: &'static str,
        page: Page,
        cx: &mut Context<Self>,
    ) -> Button {
        Button::new(id)
            .label(label)
            .selected(self.page == page)
            .w_full()
            .on_click(
                cx.listener(move |this, event, window, cx| this.show_page(page, event, window, cx)),
            )
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .w(px(160.))
            .h_full()
            .flex_shrink_0()
            .p_4()
            .gap_2()
            .bg(cx.theme().sidebar)
            .border_r_1()
            .border_color(cx.theme().sidebar_border)
            .child(self.nav_button("images", "镜像列表", Page::Images, cx))
            .child(self.nav_button("containers", "容器列表", Page::Containers, cx))
            .child(self.nav_button("settings", "设置", Page::Settings, cx))
            .child(div().flex_1())
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        self.wslc_version
                            .as_ref()
                            .map(|version| format!("WSLC v{version}"))
                            .unwrap_or_else(|| "WSLC 未安装".to_owned()),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("DevDock v{APP_VERSION}")),
            )
            .into_any_element()
    }

    fn image_resize_handle(
        &self,
        index: usize,
        start_width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id(("image-column-resize", index))
            .h_full()
            .w(px(6.))
            .ml(px(-3.))
            .cursor_col_resize()
            .hover(|style| style.bg(cx.theme().border))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.image_column_resize = Some(ImageColumnResize {
                        index,
                        start_x: event.position.x,
                        start_width,
                    });
                    this.container_column_resize = None;
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    fn resize_table_columns(
        &mut self,
        event: &MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(resize) = self.image_column_resize {
            let width = resize.start_width + (event.position.x - resize.start_x).as_f32();
            let minimum = [30., 120., 60., 70., 100., 140.][resize.index];
            self.image_column_widths[resize.index] = width.clamp(minimum, 600.);
            cx.notify();
        }
        if let Some(resize) = self.container_column_resize {
            let width = resize.start_width + (event.position.x - resize.start_x).as_f32();
            let minimum = [120., 100., 120., 140., 140.][resize.index];
            self.container_column_widths[resize.index] = width.clamp(minimum, 600.);
            cx.notify();
        }
    }

    fn finish_table_column_resize(
        &mut self,
        _: &MouseUpEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.image_column_resize.take().is_some()
            || self.container_column_resize.take().is_some()
        {
            cx.notify();
        }
    }

    fn image_table_header(&self, visible_keys: Vec<String>, cx: &mut Context<Self>) -> AnyElement {
        let all_selected = !visible_keys.is_empty()
            && visible_keys
                .iter()
                .all(|key| self.selected_images.contains(key));
        let labels = ["镜像名称", "标签", "大小", "创建时间", "镜像 ID"];
        h_flex()
            .min_h(px(38.))
            .px_3()
            .gap_3()
            .bg(cx.theme().muted)
            .font_semibold()
            .child(
                h_flex()
                    .w(px(self.image_column_widths[0]))
                    .h_full()
                    .flex_shrink_0()
                    .justify_center()
                    .child(
                        Checkbox::new("select-all-images")
                            .checked(all_selected)
                            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                if *checked {
                                    this.selected_images.extend(visible_keys.iter().cloned());
                                } else {
                                    this.selected_images
                                        .retain(|key| !visible_keys.contains(key));
                                }
                                cx.notify();
                            })),
                    ),
            )
            .children(labels.into_iter().enumerate().map(|(label_index, label)| {
                let index = label_index + 1;
                let width = self.image_column_widths[index];
                h_flex()
                    .w(px(width))
                    .h_full()
                    .flex_shrink_0()
                    .min_w_0()
                    .child(div().min_w_0().flex_1().truncate().child(label))
                    .child(self.image_resize_handle(index, width, cx))
            }))
            .into_any_element()
    }

    fn container_resize_handle(
        &self,
        index: usize,
        start_width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id(("container-column-resize", index))
            .h_full()
            .w(px(6.))
            .ml(px(-3.))
            .cursor_col_resize()
            .hover(|style| style.bg(cx.theme().border))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.container_column_resize = Some(ContainerColumnResize {
                        index,
                        start_x: event.position.x,
                        start_width,
                    });
                    this.image_column_resize = None;
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    fn container_table_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let labels = ["容器名称", "状态", "镜像名称", "端口", "容器 ID"];
        h_flex()
            .min_h(px(38.))
            .px_3()
            .gap_3()
            .bg(cx.theme().muted)
            .font_semibold()
            .children(labels.into_iter().enumerate().map(|(index, label)| {
                let width = self.container_column_widths[index];
                h_flex()
                    .w(px(width))
                    .h_full()
                    .flex_shrink_0()
                    .min_w_0()
                    .child(div().min_w_0().flex_1().truncate().child(label))
                    .child(self.container_resize_handle(index, width, cx))
            }))
            .into_any_element()
    }

    fn image_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let name = self.image_name_query.read(cx).value().to_lowercase();
        let id = self.image_id_query.read(cx).value().to_lowercase();
        let rows: Vec<_> = self
            .images
            .iter()
            .filter(|image| {
                image.repository.to_lowercase().contains(&name)
                    && image.id.to_lowercase().contains(&id)
            })
            .collect();
        let visible_keys = rows.iter().map(|image| image.key()).collect();
        let widths = self.image_column_widths;
        let table_width = widths.iter().sum::<f32>() + 84.;
        v_flex()
            .size_full()
            .gap_4()
            .child(
                h_flex()
                    .gap_2()
                    .child(Input::new(&self.image_name_query).w(px(210.)))
                    .child(Input::new(&self.image_id_query).w(px(210.)))
                    .child(div().flex_1())
                    .when(self.images_loading, |this| {
                        this.child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child("加载中..."),
                        )
                    })
                    .child(
                        Button::new("refresh-images")
                            .label("刷新")
                            .on_click(cx.listener(Self::refresh)),
                    )
                    .child(
                        Button::new("delete-images")
                            .label(format!("删除 ({})", self.selected_images.len()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !this.selected_images.is_empty() {
                                    this.dialog = Some(Dialog::DeleteImages);
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        Button::new("pull")
                            .primary()
                            .label("拉取镜像")
                            .on_click(cx.listener(Self::open_pull)),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("image-table-horizontal-scroll")
                            .size_full()
                            .track_scroll(&self.image_horizontal_scroll)
                            .overflow_x_scroll()
                            .child(
                                v_flex()
                                    .h_full()
                                    .w(px(table_width))
                                    .flex_shrink_0()
                                    .child(self.image_table_header(visible_keys, cx))
                                    .child(v_flex().flex_1().overflow_y_scrollbar().children(
                                        rows.into_iter().map(|image| {
                                            let key = image.key();
                                            let checkbox_key = key.clone();
                                            let selected = self.selected_images.contains(&key);
                                            let full_id = image.id.clone();
                                            let display_id = abbreviated_id(&full_id);
                                            let menu_image_name =
                                                format!("{}:{}", image.repository, image.tag);
                                            let menu_image_id = full_id.clone();
                                            h_flex()
                                        .id(SharedString::from(key.clone()))
                                        .min_h(px(42.))
                                        .px_3()
                                        .gap_3()
                                        .border_b_1()
                                        .border_color(cx.theme().border)
                                        .when(selected, |row| row.bg(cx.theme().accent))
                                        .hover(|row| row.bg(cx.theme().accent.opacity(0.55)))
                                        .on_mouse_down(
                                            MouseButton::Right,
                                            cx.listener(
                                                move |this, event: &MouseDownEvent, _, cx| {
                                                    cx.stop_propagation();
                                                    this.context_menu =
                                                        Some(ListContextMenu::Image {
                                                            position: event.position,
                                                            name: menu_image_name.clone(),
                                                            id: menu_image_id.clone(),
                                                        });
                                                    cx.notify();
                                                },
                                            ),
                                        )
                                        .child(
                                            h_flex()
                                                .w(px(widths[0]))
                                                .h_full()
                                                .flex_shrink_0()
                                                .justify_center()
                                                .child(
                                                    Checkbox::new(SharedString::from(format!(
                                                        "select-image-{checkbox_key}"
                                                    )))
                                                    .checked(selected)
                                                    .on_click(cx.listener(
                                                        move |this, checked: &bool, _, cx| {
                                                            if *checked {
                                                                this.selected_images
                                                                    .insert(checkbox_key.clone());
                                                            } else {
                                                                this.selected_images
                                                                    .remove(&checkbox_key);
                                                            }
                                                            cx.notify();
                                                        },
                                                    )),
                                                ),
                                        )
                                        .child(cell(&image.repository, widths[1]))
                                        .child(cell(&image.tag, widths[2]))
                                        .child(cell(&image.size, widths[3]))
                                        .child(cell(&image.created_at, widths[4]))
                                        .child(
                                            h_flex()
                                                .w(px(widths[5]))
                                                .flex_shrink_0()
                                                .min_w_0()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .text_sm()
                                                        .font_family("monospace")
                                                        .child(display_id),
                                                )
                                                .child(self.copy_id_button(
                                                    format!("copy-image-id-{full_id}"),
                                                    full_id,
                                                    cx,
                                                )),
                                        )
                                        }),
                                    )),
                            ),
                    )
                    .child(
                        Scrollbar::horizontal(&self.image_horizontal_scroll)
                            .scroll_size(size(px(table_width), px(0.)))
                            .scrollbar_show(ScrollbarShow::Always),
                    ),
            )
            .into_any_element()
    }

    fn container_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let name = self.container_name_query.read(cx).value().to_lowercase();
        let image_query = self.container_image_query.read(cx).value().to_lowercase();
        let rows = self.containers.iter().filter(|container| {
            container.names.to_lowercase().contains(&name)
                && container.image.to_lowercase().contains(&image_query)
        });
        let running = self
            .selected_container()
            .is_some_and(|container| container.state.eq_ignore_ascii_case("running"));
        let widths = self.container_column_widths;
        let table_width = widths.iter().sum::<f32>() + 72.;
        v_flex()
            .size_full()
            .gap_4()
            .child(
                h_flex()
                    .gap_2()
                    .child(Input::new(&self.container_name_query).w(px(210.)))
                    .child(Input::new(&self.container_image_query).w(px(210.)))
                    .child(div().flex_1())
                    .when(self.containers_loading, |this| {
                        this.child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child("加载中..."),
                        )
                    })
                    .child(
                        Button::new("refresh-containers")
                            .label("刷新")
                            .on_click(cx.listener(Self::refresh)),
                    )
                    .child(
                        Button::new("delete-container")
                            .label("删除")
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.selected_container.is_some() {
                                    this.dialog = Some(Dialog::DeleteContainer);
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        Button::new("shell")
                            .label("Shell")
                            .on_click(cx.listener(Self::open_shell)),
                    )
                    .child(
                        Button::new("container-operation")
                            .label(if running { "停止" } else { "启动" })
                            .on_click(cx.listener(Self::operate_container)),
                    )
                    .child(
                        Button::new("create")
                            .primary()
                            .label("创建容器")
                            .on_click(cx.listener(Self::open_create)),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("container-table-horizontal-scroll")
                            .size_full()
                            .track_scroll(&self.container_horizontal_scroll)
                            .overflow_x_scroll()
                            .child(
                                v_flex()
                                    .h_full()
                                    .w(px(table_width))
                                    .flex_shrink_0()
                                    .child(self.container_table_header(cx))
                                    .child(v_flex().flex_1().overflow_y_scrollbar().children(
                                        rows.map(|container| {
                                            let id = container.id.clone();
                                            let selection_id = id.clone();
                                            let display_id = abbreviated_id(&id);
                                            let menu_container_name = container.names.clone();
                                            let menu_container_id = id.clone();
                                            let selected =
                                                self.selected_container.as_ref() == Some(&id);
                                            h_flex()
                                        .id(SharedString::from(id.clone()))
                                        .min_h(px(42.))
                                        .px_3()
                                        .gap_3()
                                        .border_b_1()
                                        .border_color(cx.theme().border)
                                        .when(selected, |row| row.bg(cx.theme().accent))
                                        .hover(|row| row.bg(cx.theme().accent.opacity(0.55)))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.selected_container = Some(selection_id.clone());
                                            cx.notify();
                                        }))
                                        .on_mouse_down(
                                            MouseButton::Right,
                                            cx.listener(
                                                move |this, event: &MouseDownEvent, _, cx| {
                                                    cx.stop_propagation();
                                                    this.context_menu =
                                                        Some(ListContextMenu::Container {
                                                            position: event.position,
                                                            name: menu_container_name.clone(),
                                                            id: menu_container_id.clone(),
                                                        });
                                                    cx.notify();
                                                },
                                            ),
                                        )
                                        .child(cell(&container.names, widths[0]))
                                        .child(cell(&container.status, widths[1]))
                                        .child(cell(&container.image, widths[2]))
                                        .child(cell(&container.ports, widths[3]))
                                        .child(
                                            h_flex()
                                                .w(px(widths[4]))
                                                .flex_shrink_0()
                                                .min_w_0()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .flex_1()
                                                        .truncate()
                                                        .text_sm()
                                                        .font_family("monospace")
                                                        .child(display_id),
                                                )
                                                .child(self.copy_id_button(
                                                    format!("copy-container-id-{id}"),
                                                    id,
                                                    cx,
                                                )),
                                        )
                                        }),
                                    )),
                            ),
                    )
                    .child(
                        Scrollbar::horizontal(&self.container_horizontal_scroll)
                            .scroll_size(size(px(table_width), px(0.)))
                            .scrollbar_show(ScrollbarShow::Always),
                    ),
            )
            .into_any_element()
    }

    fn settings_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let dark = cx.theme().mode == ThemeMode::Dark;
        v_flex()
            .size_full()
            .gap_4()
            .child(
                v_flex()
                    .p_5()
                    .gap_3()
                    .rounded_lg()
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(div().font_semibold().child("主题色"))
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("选择应用界面的显示颜色"),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("theme-light")
                                    .label("白色")
                                    .selected(!dark)
                                    .on_click(cx.listener(Self::use_light_theme)),
                            )
                            .child(
                                Button::new("theme-dark")
                                    .label("黑色")
                                    .selected(dark)
                                    .on_click(cx.listener(Self::use_dark_theme)),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .p_5()
                    .rounded_lg()
                    .border_1()
                    .border_color(cx.theme().border)
                    .child("WSLC 状态")
                    .child(div().flex_1())
                    .child(
                        Button::new("refresh-wslc")
                            .label("重新检测 WSLC")
                            .on_click(cx.listener(Self::refresh)),
                    ),
            )
            .into_any_element()
    }

    fn dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = self.dialog?;
        let (title, body, submit): (&str, AnyElement, Button) = match dialog {
            Dialog::Pull => (
                "拉取镜像",
                v_flex()
                    .gap_2()
                    .child("从镜像仓库下载镜像到本地")
                    .child(Input::new(&self.pull_image))
                    .into_any_element(),
                Button::new("submit-pull")
                    .primary()
                    .label("开始拉取")
                    .on_click(cx.listener(Self::submit_pull)),
            ),
            Dialog::Create => (
                "创建容器",
                v_flex()
                    .gap_3()
                    .child("容器将以分离模式启动")
                    .child(
                        Select::new(&self.create_image)
                            .w_full()
                            .placeholder("请选择本地镜像")
                            .empty(
                                div()
                                    .p_3()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("暂无本地镜像，请先拉取镜像"),
                            ),
                    )
                    .child(Input::new(&self.create_name))
                    .child(Input::new(&self.create_ports))
                    .into_any_element(),
                Button::new("submit-create")
                    .primary()
                    .label("创建")
                    .on_click(cx.listener(Self::submit_create)),
            ),
            Dialog::DeleteImages => (
                "确认删除镜像",
                div()
                    .child(format!(
                        "即将删除 {} 个镜像，此操作无法撤销。",
                        self.selected_images.len()
                    ))
                    .into_any_element(),
                Button::new("confirm-delete-images")
                    .label("确认删除")
                    .on_click(cx.listener(Self::confirm_delete_images)),
            ),
            Dialog::DeleteContainer => (
                "确认删除容器",
                div()
                    .child("容器及其中未持久化的数据将被删除。")
                    .into_any_element(),
                Button::new("confirm-delete-container")
                    .label("确认删除")
                    .on_click(cx.listener(Self::confirm_delete_container)),
            ),
        };
        Some(
            div()
                .absolute()
                .inset_0()
                .bg(gpui::black().opacity(0.45))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    v_flex()
                        .w(px(480.))
                        .p_6()
                        .gap_5()
                        .rounded_xl()
                        .bg(cx.theme().background)
                        .border_1()
                        .border_color(cx.theme().border)
                        .shadow_xl()
                        .child(div().text_xl().font_bold().child(title.to_owned()))
                        .child(body)
                        .child(
                            h_flex()
                                .justify_end()
                                .gap_2()
                                .child(
                                    Button::new("cancel-dialog")
                                        .label("取消")
                                        .on_click(cx.listener(Self::close_dialog)),
                                )
                                .child(submit),
                        ),
                )
                .into_any_element(),
        )
    }

    fn title_bar(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let is_maximized = window.is_maximized();
        h_flex()
            .h(px(38.))
            .w_full()
            .flex_shrink_0()
            .border_b_1()
            .border_color(cx.theme().title_bar_border)
            .bg(cx.theme().title_bar)
            .child(
                h_flex()
                    .h_full()
                    .flex_1()
                    .min_w_0()
                    .pl(px(9.))
                    .gap_2()
                    .window_control_area(WindowControlArea::Drag)
                    .child(div().text_sm().font_semibold().child("DevDock"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("WSLC 管理工具"),
                    ),
            )
            .child(window_control(
                "window-minimize",
                WindowControlArea::Min,
                false,
                minimize_icon(),
                cx,
            ))
            .child(window_control(
                "window-maximize",
                WindowControlArea::Max,
                false,
                maximize_icon(is_maximized),
                cx,
            ))
            .child(window_control(
                "window-close",
                WindowControlArea::Close,
                true,
                close_icon(),
                cx,
            ))
            .into_any_element()
    }
}

impl Render for DevDock {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_create_image_options(window, cx);
        v_flex()
            .id("app-root")
            .relative()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .on_mouse_move(cx.listener(Self::resize_table_columns))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(Self::finish_table_column_resize),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(Self::finish_table_column_resize),
            )
            .child(self.title_bar(window, cx))
            .child(
                h_flex().flex_1().min_h_0().child(self.sidebar(cx)).child(
                    v_flex()
                        .min_w_0()
                        .h_full()
                        .flex_1()
                        .child(div().flex_1().min_h_0().p_5().child(match self.page {
                            Page::Images => self.image_page(cx),
                            Page::Containers => self.container_page(cx),
                            Page::Settings => self.settings_page(cx),
                        }))
                        .child(
                            div()
                                .min_h(px(32.))
                                .px_4()
                                .flex()
                                .items_center()
                                .border_t_1()
                                .border_color(cx.theme().border)
                                .text_sm()
                                .text_color(if self.status_error {
                                    cx.theme().red
                                } else {
                                    cx.theme().muted_foreground
                                })
                                .child(self.status.clone()),
                        ),
                ),
            )
            .children(self.dialog(cx))
            .children(self.list_context_menu(cx))
            .into_any_element()
    }
}

fn window_control(
    id: &'static str,
    area: WindowControlArea,
    is_close: bool,
    icon: AnyElement,
    cx: &App,
) -> impl IntoElement {
    let hover_background = if is_close {
        cx.theme().danger
    } else {
        cx.theme().secondary_hover
    };
    let hover_foreground = if is_close {
        cx.theme().danger_foreground
    } else {
        cx.theme().foreground
    };
    div()
        .id(id)
        .h_full()
        .w(px(46.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .window_control_area(area)
        .hover(move |style| style.bg(hover_background).text_color(hover_foreground))
        .child(icon)
}

fn minimize_icon() -> AnyElement {
    div()
        .text_size(px(17.))
        .line_height(px(17.))
        .child("−")
        .into_any_element()
}

fn maximize_icon(is_maximized: bool) -> AnyElement {
    div()
        .text_size(px(if is_maximized { 15. } else { 16. }))
        .line_height(px(16.))
        .child(if is_maximized { "❐" } else { "□" })
        .into_any_element()
}

fn close_icon() -> AnyElement {
    div()
        .text_size(px(18.))
        .line_height(px(18.))
        .child("×")
        .into_any_element()
}

fn input(
    window: &mut Window,
    cx: &mut Context<DevDock>,
    placeholder: &'static str,
) -> Entity<InputState> {
    cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
}

fn cell(value: impl Into<SharedString>, width: f32) -> Div {
    div()
        .w(px(width))
        .flex_shrink_0()
        .truncate()
        .text_sm()
        .child(value.into())
}

fn abbreviated_id(id: &str) -> String {
    let id = id.strip_prefix("sha256:").unwrap_or(id);
    if id.chars().count() > 12 {
        format!("{}…", id.chars().take(12).collect::<String>())
    } else {
        id.to_owned()
    }
}

impl ImageRow {
    fn key(&self) -> String {
        format!("{}\0{}\0{}", self.repository, self.tag, self.id)
    }

    fn command_target(&self) -> String {
        if self.repository == "<none>" || self.tag == "<none>" {
            self.id.clone()
        } else {
            format!("{}:{}", self.repository, self.tag)
        }
    }
}

impl From<WslcImage> for ImageRow {
    fn from(image: WslcImage) -> Self {
        Self {
            repository: image.repository,
            tag: image.tag,
            id: image.id,
            created_at: relative_time(image.created),
            size: human_size(image.size),
        }
    }
}

impl From<WslcContainer> for ContainerRow {
    fn from(container: WslcContainer) -> Self {
        let state = match container.state {
            1 => "created",
            2 => "running",
            3 => "exited",
            4 => "paused",
            _ => "unknown",
        };
        Self {
            id: container.id,
            names: container.name,
            image: container.image,
            status: format!("{} {}", state, relative_time(container.state_changed_at)),
            state: state.to_owned(),
            ports: format_ports(&container.ports),
        }
    }
}

fn push_option(args: &mut Vec<String>, option: &str, value: &str) {
    let value = value.trim();
    if !value.is_empty() {
        args.extend([option.to_owned(), value.to_owned()]);
    }
}

fn format_ports(ports: &[WslcPort]) -> String {
    if ports.is_empty() {
        return "-".to_owned();
    }
    ports
        .iter()
        .map(|port| {
            let protocol = match port.protocol {
                6 => "tcp".to_owned(),
                17 => "udp".to_owned(),
                value => value.to_string(),
            };
            let address = if port.binding_address.contains(':') {
                format!("[{}]", port.binding_address)
            } else {
                port.binding_address.clone()
            };
            format!(
                "{address}:{} -> {}/{}",
                port.host_port, port.container_port, protocol
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn wslc_json<T: for<'de> Deserialize<'de>>(args: &[&str]) -> Result<Vec<T>, String> {
    serde_json::from_str(&run_wslc_args(args)?)
        .map_err(|error| format!("无法解析 WSLC 返回数据：{error}"))
}

fn run_wslc_args<I, S>(args: I) -> Result<String, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let output = Command::new(wslc_executable())
        .args(args)
        .output()
        .map_err(|error| format!("无法运行 wslc，请确认 WSLC 已安装：{error}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    } else {
        let error = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        Err(if error.is_empty() {
            format!("WSLC 命令执行失败（{}）", output.status)
        } else {
            error
        })
    }
}

fn wslc_executable() -> std::path::PathBuf {
    if let Some(program_files) = std::env::var_os("ProgramFiles") {
        let path = std::path::PathBuf::from(program_files)
            .join("WSL")
            .join("wslc.exe");
        if path.is_file() {
            return path;
        }
    }
    "wslc".into()
}

fn get_wslc_version() -> Option<String> {
    Command::new(wslc_executable())
        .arg("--version")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| {
            let version = String::from_utf8_lossy(&output.stdout)
                .trim()
                .strip_prefix("wslc ")
                .unwrap_or_default()
                .trim()
                .to_owned();
            (!version.is_empty()).then_some(version)
        })
}

fn relative_time(timestamp: u64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(timestamp, |duration| duration.as_secs());
    let seconds = now.saturating_sub(timestamp);
    if seconds < 60 {
        format!("{seconds} 秒前")
    } else if seconds < 3_600 {
        format!("{} 分钟前", seconds / 60)
    } else if seconds < 86_400 {
        format!("{} 小时前", seconds / 3_600)
    } else if seconds < 2_592_000 {
        format!("{} 天前", seconds / 86_400)
    } else if seconds < 31_536_000 {
        format!("{} 个月前", seconds / 2_592_000)
    } else {
        format!("{} 年前", seconds / 31_536_000)
    }
}

fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1_000.0 && unit < UNITS.len() - 1 {
        size /= 1_000.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{} {}", bytes, UNITS[unit])
    } else {
        format!("{size:.2} {}", UNITS[unit])
    }
}

fn main() {
    Application::new().run(|cx: &mut App| {
        gpui_component::init(cx);
        let bounds = Bounds::centered(None, size(px(1100.), px(700.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(800.), px(500.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("DevDock - WSLC 管理工具".into()),
                    appears_transparent: true,
                    traffic_light_position: None,
                }),
                ..Default::default()
            },
            |window, cx| {
                let view = cx.new(|cx| DevDock::new(window, cx));
                cx.new(|cx| Root::new(view, window, cx))
            },
        )
        .expect("failed to open DevDock window");
        cx.activate(true);
    });
}
