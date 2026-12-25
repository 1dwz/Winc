//! 插件提供的语言服务器、调试适配器、格式化和修正命令。

use super::*;

/// 收集各插件的工具时共用的设置和位置。
pub(super) struct ToolPlugins<'a> {
    pub(super) config: &'a Config,
    pub(super) platform: Option<Platform>,
    pub(super) home: Option<&'a str>,
}

/// 按平台去重把一条工具记录加入 `entries`。与已有条目平台重叠时只在其余平台加入并返回错误，
/// 错误值为重叠条目是否都来自同一来源。
pub(super) fn push_tool_entry<T>(
    entries: &mut Vec<ToolEntry<T>>,
    (platforms, bins, needs): (Platforms, Bins, Requires),
    value: T,
    source: Arc<str>,
) -> Result<(), bool> {
    let mut available = platforms;
    let mut same = true;
    for (used, _, earlier, ..) in entries.iter() {
        if platforms.without(*used) != platforms {
            same &= Arc::ptr_eq(earlier, &source);
        }
        available = available.without(*used);
    }
    let overlap = available != platforms;
    if !available.is_empty() {
        entries.push((available, value, source, bins, needs));
    }
    if overlap { Err(same) } else { Ok(()) }
}

/// 加入一种语言的工具。与已有条目的系统重叠时只在其余系统上加入并返回错误，错误值为重叠的
/// 条目是否都来自同一来源。
pub(super) fn insert_tool<T>(
    map: &mut ToolTable<T>,
    id: &'static str,
    place: (Platforms, Bins, Requires),
    value: T,
    source: Arc<str>,
) -> Result<(), bool> {
    push_tool_entry(map.entry(id).or_default(), place, value, source)
}

/// 加入插件声明的调试适配器，按调试器类型 `name` 去重。
///
/// 同一插件在相同平台、相同命令下为同一种调试器补充其他语言时合并到同一适配器中，否则按平台重叠
/// 报告重复或冲突。不同调试器类型即使对应同一语言也互不冲突。
pub(super) fn insert_debugger(
    map: &mut DebuggerTable,
    name: &str,
    place: (Platforms, Bins, Requires),
    value: Adapter,
    source: Arc<str>,
) -> Result<(), bool> {
    let entries = map.entry(name.to_owned()).or_default();
    for (used, existing, earlier, ..) in entries.iter_mut() {
        if *used == place.0
            && Arc::ptr_eq(earlier, &source)
            && existing.commands == value.commands
            && existing.port == value.port
            && existing.defaults == value.defaults
            && existing.runs_file == value.runs_file
            && existing.bins == value.bins
            && existing.env == value.env
        {
            for language in &value.languages {
                if !existing.languages.contains(language) {
                    existing.languages.push(language.clone());
                }
            }
            return Ok(());
        }
    }
    push_tool_entry(entries, place, value, source)
}

pub(super) fn tool_on<'a, T>(
    map: &'a ToolTable<T>,
    id: &str,
    platform: Option<Platform>,
) -> Option<(&'a T, &'a str)> {
    map.get(id)?
        .iter()
        .find(|(platforms, ..)| matches_platform(*platforms, platform))
        .map(|(_, command, source, ..)| (command, source.as_ref()))
}

/// 返回插件为语言 `id` 在 `platform` 上的工具指定的存放程序的目录，以及插件需要的程序。
pub(super) fn place_on<T>(
    map: &ToolTable<T>,
    id: &str,
    platform: Option<Platform>,
) -> Option<(Bins, Requires)> {
    let entries = map.get(id)?;
    let entry = entries
        .iter()
        .find(|(platforms, ..)| matches_platform(*platforms, platform))?;
    Some((entry.3.clone(), Arc::clone(&entry.4)))
}

/// 返回插件各工具 `localBin` 列出的目录的合集，没有工具列出时为 `None`。
pub(in crate::app::plugins) fn plugin_bins(plugin: &Plugin) -> Bins {
    let tools = (plugin.language_servers.iter())
        .chain(&plugin.debuggers)
        .chain(&plugin.formatters)
        .chain(&plugin.fixers);
    let mut bins: Vec<String> = Vec::new();
    for bin in tools.flat_map(|tool| tool.local_bin.iter().flatten()) {
        if !bins.contains(bin) {
            bins.push(bin.clone());
        }
    }
    (!bins.is_empty()).then(|| Arc::from(bins))
}

/// 返回工具 `tool` 在其各系统上的命令，命令相同的系统共用一项。设置按 `values` 代入，值为空的
/// 选项代入该系统上的 `discover.auto`。工具命令不经过 shell，路径设置与 `auto` 开头的 `~/` 在
/// 代入前按 `home` 展开。引用无法代入时返回 `None`。
pub(super) fn tool_commands(
    tool: &plugin::Tool,
    plugin: &Plugin,
    values: &BTreeMap<String, String>,
    home: Option<&str>,
) -> Option<Vec<(Platforms, String)>> {
    let mut commands: Vec<(Platforms, String)> = Vec::new();
    for platform in tool.platforms.iter() {
        let value = |key: &str| {
            let setting = plugin.settings.iter().find(|setting| setting.key == key)?;
            let value = values.get(key)?;
            let auto = (setting.discover.as_ref())
                .and_then(|discover| discover.auto_on(Some(platform)))
                .filter(|_| value.is_empty());
            Some(match home {
                Some(home) if setting.is_path() || auto.is_some() => {
                    plugin::expand_home(auto.unwrap_or(value), home)
                }
                _ => auto.unwrap_or(value).to_owned(),
            })
        };
        let command = plugin::tool_command(&tool.command, value)?;
        match commands.iter_mut().find(|(_, seen)| *seen == command) {
            Some((platforms, _)) => *platforms = platforms.with(platform),
            None => commands.push((Platforms::default().with(platform), command)),
        }
    }
    Some(commands)
}

impl Contributions {
    /// 收集插件 `plugin` 的工具。`tools_only` 为 `true` 时只收集语言服务器和调试适配器。
    pub(super) fn add_tools(
        &mut self,
        plugin: &Plugin,
        (grants, tools_only): (&[Permission], bool),
        place: &ToolPlugins,
        lookup: impl Fn(&str) -> Option<&'static winc_syntax::Language>,
        problems: &mut Vec<String>,
    ) {
        let source = Arc::<str>::from(plugin.name.as_str());
        let (values, _) = setting_values(plugin, place.config.plugins_settings.get(&plugin.id));
        let plugin_needs = required(&plugin.requires, plugin, &values);
        let settings = super::super::interface::setting_lookup(plugin, place.config);
        for (field, tools) in [
            ("languageServers", &plugin.language_servers),
            ("debuggers", &plugin.debuggers),
            ("formatters", &plugin.formatters),
            ("fixers", &plugin.fixers),
        ] {
            if tools_only && !matches!(field, "languageServers" | "debuggers") {
                continue;
            }
            for tool in tools {
                if !tool.when.settings_hold(&settings) {
                    continue;
                }
                if (!grants.contains(&Permission::Process)
                    && tool
                        .env
                        .iter()
                        .any(|(name, _)| plugin::changes_program_lookup(name)))
                    || (field == "debuggers" && !grants.contains(&Permission::Process))
                    || !tool.platforms.iter().all(|platform| {
                        plugin::permits_tool(grants, &tool.command, platform == Platform::Windows)
                    })
                {
                    problems.push(uncovered(field, &tool.command));
                    continue;
                }
                let Some(language) = lookup(&tool.language) else {
                    if matches_platform(tool.platforms, place.platform) {
                        problems.push(t!(
                            "settings-plugin-unknown-language",
                            id = tool.language.as_str()
                        ));
                    }
                    continue;
                };
                let Some(commands) = tool_commands(tool, plugin, &values, place.home) else {
                    problems.push(t!(
                        "settings-plugin-tool-skipped",
                        field = field,
                        command = tool.command.as_str()
                    ));
                    continue;
                };
                let mut inserted = Ok(());
                let mut conflict_target = language.id.to_owned();
                for (platforms, command) in commands {
                    let source = Arc::clone(&source);
                    let bins = tool.local_bin.as_deref().map(Arc::from);
                    let entry_place = (platforms, bins.clone(), Arc::clone(&plugin_needs));
                    let id = language.id;
                    let added = match field {
                        "languageServers" => {
                            let mut entry = winc_config::LspCommand::from(command);
                            entry.env.clone_from(&tool.env);
                            insert_tool(&mut self.lsp, id, entry_place, vec![entry], source)
                        }
                        "debuggers" => {
                            let Some(debugger) = &tool.debugger else {
                                continue;
                            };
                            conflict_target.clone_from(&debugger.name);
                            let adapter =
                                Adapter::from_plugin(debugger, id, command, bins, tool.env.clone());
                            insert_debugger(
                                &mut self.debug,
                                &debugger.name,
                                entry_place,
                                adapter,
                                source,
                            )
                        }
                        "formatters" => {
                            let entry = (command, tool.format_on_save);
                            insert_tool(&mut self.format, id, entry_place, entry, source)
                        }
                        _ => insert_tool(&mut self.fix, id, entry_place, command, source),
                    };
                    inserted = inserted.and(added);
                }
                if let Err(same) = inserted {
                    let report = if same { repeated } else { conflict };
                    problems.push(report(field, &conflict_target));
                }
            }
        }
    }
}
