pub fn build_window_initial_script(
    initial_theme_mode: &str,
    dark_background: &str,
    light_background: &str,
    double_click_action: &str,
) -> String {
    let theme_mode = match initial_theme_mode {
        "dark" => "dark",
        "light" => "light",
        _ => "system",
    };
    format!(
        r#"
    window.__VERGE_INITIAL_THEME_MODE = "{theme_mode}";
    window.__VERGE_INITIAL_THEME_COLORS = {{
        darkBg: "{dark_background}",
        lightBg: "{light_background}",
    }};
    window.__VERGE_CHROME = {{ doubleClickAction: "{double_click_action}" }};
{script}
"#,
        theme_mode = theme_mode,
        dark_background = dark_background,
        light_background = light_background,
        double_click_action = double_click_action,
        script = WINDOW_INITIAL_SCRIPT,
    )
}

/// Maps the macOS "double-click a window's title bar" preference to the action the
/// drag region performs. Any unknown or absent value keeps the previous maximize toggle.
pub fn normalize_double_click_action(preference: Option<&str>) -> &'static str {
    match preference.map(str::to_ascii_lowercase).as_deref() {
        Some("minimize") => "minimize",
        Some("none") | Some("no action") => "none",
        _ => "toggleMaximize",
    }
}

pub const WINDOW_INITIAL_SCRIPT: &str = r##"
    console.log('[Tauri] 窗口初始化脚本开始执行');

    const initialColors = (() => {
        try {
            const colors = window.__VERGE_INITIAL_THEME_COLORS;
            if (colors && typeof colors === "object") {
                const { darkBg, lightBg } = colors;
                if (typeof darkBg === "string" && typeof lightBg === "string") {
                    return { darkBg, lightBg };
                }
            }
        } catch (error) {
            console.warn("[Tauri] 读取初始主题颜色失败:", error);
        }
        return { darkBg: "#2E303D", lightBg: "#F5F5F5" };
    })();

    const prefersDark = (() => {
        try {
            return !!window.matchMedia && window.matchMedia("(prefers-color-scheme: dark)")?.matches;
        } catch (error) {
            console.warn("[Tauri] 读取系统主题失败:", error);
            return false;
        }
    })();

    const initialThemeMode = typeof window.__VERGE_INITIAL_THEME_MODE === "string"
        ? window.__VERGE_INITIAL_THEME_MODE
        : "system";

    let initialTheme = prefersDark ? "dark" : "light";
    if (initialThemeMode === "dark") {
        initialTheme = "dark";
    } else if (initialThemeMode === "light") {
        initialTheme = "light";
    }

    const applyInitialTheme = (theme) => {
        const isDark = theme === "dark";
        const root = document.documentElement;
        const bgColor = isDark ? initialColors.darkBg : initialColors.lightBg;
        const textColor = isDark ? "#ffffff" : "#333";
        if (root) {
            root.dataset.theme = theme;
            root.style.setProperty("--bg-color", bgColor);
            root.style.setProperty("--text-color", textColor);
            root.style.backgroundColor = bgColor;
            root.style.colorScheme = isDark ? "dark" : "light";
            root.style.color = textColor;
        }
        const paintBody = () => {
            if (!document.body) return;
            document.body.style.color = textColor;
        };
        if (document.readyState === "loading") {
            document.addEventListener("DOMContentLoaded", paintBody, { once: true });
        } else {
            paintBody();
        }
        try {
            localStorage.setItem("verge-theme-mode-cache", theme);
        } catch (error) {
            console.warn("[Tauri] 缓存主题模式失败:", error);
        }
        return isDark;
    };

    applyInitialTheme(initialTheme);

    console.log('[Tauri] 窗口初始化脚本执行完成');
"##;

#[cfg(test)]
mod tests {
    use super::normalize_double_click_action;

    #[test]
    fn double_click_action_follows_the_system_preference() {
        assert_eq!(normalize_double_click_action(Some("Maximize")), "toggleMaximize");
        assert_eq!(normalize_double_click_action(Some("Minimize")), "minimize");
        assert_eq!(normalize_double_click_action(Some("None")), "none");
        assert_eq!(normalize_double_click_action(Some("No Action")), "none");
    }

    #[test]
    fn double_click_action_defaults_to_maximize() {
        assert_eq!(normalize_double_click_action(None), "toggleMaximize");
        assert_eq!(normalize_double_click_action(Some("Zoom")), "toggleMaximize");
    }
}
