//! 随程序发布的官方插件中的调试适配器，不要求插件已安装：设置页和提示由此列出适配器，使用时才安装的
//! 插件由此说明能调试哪些语言。

use std::sync::{Arc, LazyLock};

use winc_config::plugin::Debugger;

use super::launch::Adapter;
use crate::app::App;
use crate::app::plugins::shipped_plugins;

/// 全部官方插件的标识和适配器，每种语言一项，按插件的顺序排列。
static SHIPPED: LazyLock<Vec<(&'static str, Adapter)>> = LazyLock::new(|| {
    let tools = shipped_plugins().iter().flat_map(|plugin| {
        let tools = plugin.debuggers.iter();
        tools.filter_map(move |tool| Some((plugin, tool, tool.debugger.as_ref()?)))
    });
    let adapters = tools.map(|(plugin, tool, declared)| {
        let adapter = Adapter {
            declared: Arc::clone(declared),
            commands: Vec::new(),
            languages: vec![&tool.language],
            official: true,
            bins: None,
            env: Vec::new(),
            interpreter: Arc::default(),
        };
        (plugin.id.as_str(), adapter)
    });
    adapters.collect()
});

/// 返回官方插件的各种适配器，同类型的只取第一个，按插件的顺序排列。
pub(crate) fn shipped_debuggers() -> impl Iterator<Item = &'static Debugger> {
    let declared = || SHIPPED.iter().map(|(_, adapter)| &*adapter.declared);
    (declared().enumerate())
        .filter(move |(index, debugger)| {
            !(declared().take(*index)).any(|earlier| earlier.name == debugger.name)
        })
        .map(|(_, debugger)| debugger)
}

/// 返回生成调试配置时用于 C、C++ 和 Rust 的适配器的类型，没有时为空。
pub(crate) fn native_debugger() -> &'static str {
    (shipped_debuggers().find(|debugger| debugger.native)).map_or("", |debugger| &debugger.name)
}

/// 返回语言 `id` 在官方插件的各种语言中的位置，没有时排在最后。
pub(super) fn language_order(id: &str) -> usize {
    let mut languages = SHIPPED.iter().map(|(_, adapter)| adapter.languages[0]);
    (languages.position(|language| language == id)).unwrap_or(usize::MAX)
}

impl App {
    /// 返回使用时才安装的官方插件的适配器，不含用户移除了的插件的。
    pub(super) fn offered_debuggers(&self) -> impl Iterator<Item = &Adapter> {
        (SHIPPED.iter())
            .filter(|(plugin, _)| !self.official_removed(plugin))
            .map(|(_, adapter)| adapter)
    }

    /// 返回用户移除了的官方插件中适用于语言 `language` 的适配器的类型。
    pub(super) fn removed_debugger(&self, language: &str) -> Option<&'static str> {
        (SHIPPED.iter())
            .find(|(plugin, adapter)| adapter.debugs(language) && self.official_removed(plugin))
            .map(|(_, adapter)| adapter.declared.name.as_str())
    }
}
