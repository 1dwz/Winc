//! 已启用插件提供的调试适配器。

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use winc_config::plugin::{Platform, Platforms};

use super::super::platforms::matches_platform;
use crate::app::debug::Adapter;

/// 一个插件在部分系统上提供的适配器，和插件的名称。
type Entry = (Platforms, Adapter, Arc<str>);

/// 插件提供的调试适配器。官方插件的排在其他插件之后，只在没有别的同类型适配器时使用。
#[derive(Debug, Default, PartialEq)]
pub(super) struct Debuggers {
    /// 官方插件以外的适配器，按类型归类，同一类型在每个系统上只有一个。
    others: BTreeMap<String, Vec<Entry>>,
    /// 官方插件的适配器，按加入的顺序排列。
    official: Vec<Entry>,
}

impl Debuggers {
    /// 加入插件 `source` 在 `platforms` 上提供的适配器。
    ///
    /// 同一插件中只有语言不同的适配器合为一个，官方插件的同类型适配器合为一个并使用先加入的。
    /// 官方插件以外的适配器与已有的同类型适配器系统重叠时，只在其余系统上加入并返回错误，错误值为
    /// 重叠的是否都来自同一插件。
    pub(super) fn insert(
        &mut self,
        platforms: Platforms,
        adapter: Adapter,
        source: Arc<str>,
    ) -> Result<(), bool> {
        let official = adapter.official;
        let entries = match official {
            true => &mut self.official,
            false => (self.others)
                .entry(adapter.declared.name.clone())
                .or_default(),
        };
        let mut rest = platforms;
        for (used, existing, earlier) in entries.iter_mut() {
            let same = match official {
                true => existing.declared.name == adapter.declared.name,
                false => Arc::ptr_eq(earlier, &source) && existing.same_program(&adapter),
            };
            if same && platforms.includes(*used) {
                for language in &adapter.languages {
                    if !existing.languages.contains(language) {
                        existing.languages.push(language);
                    }
                }
                rest = rest.without(*used);
            }
        }
        let wanted = rest;
        let mut same = true;
        for (used, existing, earlier) in entries.iter() {
            if existing.declared.name == adapter.declared.name && wanted.without(*used) != wanted {
                same &= Arc::ptr_eq(earlier, &source);
                rest = rest.without(*used);
            }
        }
        if !rest.is_empty() {
            entries.push((rest, adapter, source));
        }
        if rest == wanted || official {
            Ok(())
        } else {
            Err(same)
        }
    }

    /// 是否没有插件提供调试适配器。
    pub(super) fn is_empty(&self) -> bool {
        self.official.is_empty() && self.others.is_empty()
    }

    /// 返回各适配器的类型，不论用于哪种系统，不重复，按名称排列。
    pub(super) fn types(&self) -> BTreeSet<&str> {
        let official = self.official.iter();
        let official = official.map(|(_, adapter, _)| adapter.declared.name.as_str());
        (self.others.keys().map(String::as_str))
            .chain(official)
            .collect()
    }

    /// 返回在系统 `platform` 上可用的适配器，同类型的只取优先的一个。
    pub(super) fn on(&self, platform: Option<Platform>) -> impl Iterator<Item = &Adapter> {
        let fits = move |(platforms, ..): &&Entry| matches_platform(*platforms, platform);
        let replaced = move |name: &str| {
            (self.others.get(name)).is_some_and(|entries| entries.iter().any(|e| fits(&e)))
        };
        let official =
            (self.official.iter()).filter(move |(_, adapter, _)| !replaced(&adapter.declared.name));
        (self.others.values().flatten().chain(official))
            .filter(fits)
            .map(|(_, adapter, _)| adapter)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winc_config::plugin::Plugin;

    /// 其他插件的适配器只在声明的系统上代替官方插件的，两者重叠不是冲突。
    #[test]
    fn a_plugin_replaces_the_official_adapter_on_its_platforms() {
        let entries = r#"[{"type":"lldb","languages":["c","cpp"],"commands":["a","b"]},
            {"type":"lldb","language":"rust","commands":["a","b"]},
            {"type":"lldb","language":"c","command":"own","platforms":["linux"]}]"#;
        let plugin = Plugin::parse(
            &format!(
                r#"{{"id":"acme.debug","name":"Debug","version":"1.0.0","winc":">=0.2.0",
                "permissions":["process"],"contributes":{{"debuggers":{entries}}}}}"#
            ),
            "0.2.500",
        )
        .unwrap();
        assert!(plugin.problems.is_empty(), "{:?}", plugin.problems);
        let mut found = Debuggers::default();
        for (tool, language) in plugin.debuggers.iter().zip(["c", "cpp", "rust", "c"]) {
            let declared = tool.debugger.as_ref().unwrap();
            let adapter = Adapter {
                declared: Arc::clone(declared),
                commands: declared.commands.on(None).to_vec(),
                languages: vec![language],
                official: tool.command == "a",
                bins: None,
                env: Vec::new(),
                interpreter: Arc::default(),
            };
            assert_eq!(found.insert(tool.platforms, adapter, "x".into()), Ok(()));
        }
        let on = |platform| -> Vec<_> {
            let adapters = found.on(Some(platform));
            adapters
                .map(|a| (&a.commands[0][..], a.languages.clone()))
                .collect()
        };
        assert_eq!(on(Platform::Linux), [("own", vec!["c"])]);
        assert_eq!(on(Platform::Macos), [("a", vec!["c", "cpp", "rust"])]);
    }
}
