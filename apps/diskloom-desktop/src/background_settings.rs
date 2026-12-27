//! macOS 登录启动和后台扫描设置。登录状态由系统提供。
use gpui_kit::component::{
    Disableable as _, Selectable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
};
use gpui_kit::{Context, Div, ParentElement, Styled, px};

use super::{
    DiskloomApp,
    background_scan::login_label,
    macos_background::{self, LoginStatus},
    pages::{settings_section, settings_value_line},
    semantic_button::SemanticClick,
    visual::TextRole,
};

impl DiskloomApp {
    pub(super) fn background_settings(&self, cx: &mut Context<Self>) -> Div {
        let editable = self.settings_editable();
        let login = macos_background::login_status();
        let can_register = editable && login != LoginStatus::Unavailable;
        let enable_scan = editable && self.settings.default_scope.is_some();
        settings_section("macOS 后台运行")
            .child(settings_value_line(
                "settings-login-status", "登录启动", login_label(login).into(),
                format!("登录启动：{}", login_label(login)), TextRole::Value,
            ))
            .child(h_flex().flex_wrap().gap(px(8.0))
                .child(self.settings_reveal.button("settings-login-enable",
                    Button::new("settings-login-enable").accessibility_id("settings-login-enable")
                        .secondary().label("开启登录启动")
                        .disabled(!can_register || login != LoginStatus::Disabled)
                        .semantic_click(can_register && login == LoginStatus::Disabled,
                            cx.listener(|app, _, _, cx| app.set_login_start(true, cx))), true, cx))
                .child(self.settings_reveal.button("settings-login-disable",
                    Button::new("settings-login-disable").accessibility_id("settings-login-disable")
                        .secondary().label("关闭登录启动")
                        .disabled(!can_register || !matches!(login, LoginStatus::Enabled | LoginStatus::RequiresApproval))
                        .semantic_click(can_register && matches!(login, LoginStatus::Enabled | LoginStatus::RequiresApproval),
                            cx.listener(|app, _, _, cx| app.set_login_start(false, cx))), true, cx)))
            .child(settings_value_line(
                "settings-background-status", "后台只读扫描", self.background_status().into(),
                format!("后台只读扫描：{}", self.background_status()), TextRole::Value,
            ))
            .child(TextRole::Description.element().child(
                "关闭窗口后应用保留在菜单栏。启用并保存后，每 24 小时扫描已保存的默认目录。允许系统通知后，发现候选时会发送提醒。也可从菜单栏查看结果。实际清理仍需复核并确认。",
            ))
            .child(h_flex().flex_wrap().gap(px(8.0))
                .child(self.settings_reveal.button("settings-background-enable",
                    Button::new("settings-background-enable").accessibility_id("settings-background-enable")
                        .secondary().label("启用后台扫描")
                        .selected(self.settings.background_enabled)
                        .disabled(!enable_scan || self.settings.background_enabled)
                        .semantic_click(enable_scan && !self.settings.background_enabled,
                            cx.listener(|app, _, _, cx| app.set_background_enabled(true, cx))), true, cx))
                .child(self.settings_reveal.button("settings-background-disable",
                    Button::new("settings-background-disable").accessibility_id("settings-background-disable")
                        .secondary().label("停用后台扫描")
                        .disabled(!editable || !self.settings.background_enabled)
                        .semantic_click(editable && self.settings.background_enabled,
                            cx.listener(|app, _, _, cx| app.set_background_enabled(false, cx))), true, cx)))
    }
}
