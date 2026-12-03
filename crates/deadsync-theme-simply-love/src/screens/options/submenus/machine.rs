use super::super::*;

pub(in crate::screens::options) const MACHINE_OPTIONS_ROWS: &[SubRow] = &[
    SubRow {
        id: SubRowId::VisualStyle,
        label: lookup_key("OptionsMachine", "VisualStyle"),
        choices: VISUAL_STYLE_CHOICES,
        inline: true,
    },
    SubRow {
        id: SubRowId::ThemeVariant,
        label: lookup_key("OptionsMachine", "ThemeVariant"),
        choices: SRPG_VARIANT_CHOICES,
        inline: true,
    },
    SubRow {
        id: SubRowId::Font,
        label: lookup_key("OptionsMachine", "MachineFont"),
        choices: &[
            localized_choice("OptionsMachine", "MachineFontWendy"),
            localized_choice("OptionsMachine", "MachineFontMega"),
            localized_choice("OptionsMachine", "MachineFontUnprofessional"),
        ],
        inline: true,
    },
    SubRow {
        id: SubRowId::BarColor,
        label: lookup_key("OptionsMachine", "BarColor"),
        choices: &[
            localized_choice("OptionsMachine", "BarColorDefault"),
            localized_choice("OptionsMachine", "BarColorColored"),
            localized_choice("OptionsMachine", "BarColorTransparent"),
        ],
        inline: true,
    },
    SubRow {
        id: SubRowId::EvaluationStyle,
        label: lookup_key("OptionsMachine", "EvaluationStyle"),
        choices: &[
            localized_choice("OptionsMachine", "EvaluationStyleDefault"),
            localized_choice("OptionsMachine", "EvaluationStyleOpaque"),
            localized_choice("OptionsMachine", "EvaluationStyleTransparent"),
        ],
        inline: true,
    },
    SubRow {
        id: SubRowId::SelectProfile,
        label: lookup_key("OptionsMachine", "SelectProfile"),
        choices: &[
            localized_choice("Common", "Off"),
            localized_choice("Common", "On"),
        ],
        inline: true,
    },
    SubRow {
        id: SubRowId::SelectColor,
        label: lookup_key("OptionsMachine", "SelectColor"),
        choices: &[
            localized_choice("Common", "Off"),
            localized_choice("Common", "On"),
        ],
        inline: true,
    },
    SubRow {
        id: SubRowId::PreferredColor,
        label: lookup_key("OptionsMachine", "PreferredColor"),
        choices: COLOR_CHOICES,
        inline: true,
    },
    SubRow {
        id: SubRowId::SelectStyle,
        label: lookup_key("OptionsMachine", "SelectStyle"),
        choices: &[
            localized_choice("Common", "Off"),
            localized_choice("Common", "On"),
        ],
        inline: true,
    },
    SubRow {
        id: SubRowId::PreferredStyle,
        label: lookup_key("OptionsMachine", "PreferredStyle"),
        choices: &[
            localized_choice("OptionsMachine", "PreferredStyleSingle"),
            localized_choice("OptionsMachine", "PreferredStyleVersus"),
            localized_choice("OptionsMachine", "PreferredStyleDouble"),
        ],
        inline: true,
    },
    SubRow {
        id: SubRowId::SelectPlayMode,
        label: lookup_key("OptionsMachine", "SelectPlayMode"),
        choices: &[
            localized_choice("Common", "Off"),
            localized_choice("Common", "On"),
        ],
        inline: true,
    },
    SubRow {
        id: SubRowId::PreferredMode,
        label: lookup_key("OptionsMachine", "PreferredMode"),
        choices: &[
            localized_choice("OptionsMachine", "PreferredModeRegular"),
            localized_choice("OptionsMachine", "PreferredModeMarathon"),
        ],
        inline: true,
    },
    SubRow {
        id: SubRowId::EvalSummary,
        label: lookup_key("OptionsMachine", "EvalSummary"),
        choices: &[
            localized_choice("Common", "Off"),
            localized_choice("Common", "On"),
        ],
        inline: true,
    },
    SubRow {
        id: SubRowId::EasterEggs,
        label: lookup_key("OptionsMachine", "EasterEggs"),
        choices: &[
            localized_choice("Common", "Off"),
            localized_choice("Common", "On"),
        ],
        inline: true,
    },
    SubRow {
        id: SubRowId::ChristmasMode,
        label: lookup_key("OptionsMachine", "ChristmasMode"),
        choices: &[
            localized_choice("Common", "Off"),
            localized_choice("Common", "On"),
        ],
        inline: true,
    },
    SubRow {
        id: SubRowId::NiceSound,
        label: lookup_key("OptionsMachine", "NiceSound"),
        choices: &[
            localized_choice("Common", "Off"),
            localized_choice("Common", "On"),
        ],
        inline: true,
    },
    SubRow {
        id: SubRowId::NameEntry,
        label: lookup_key("OptionsMachine", "NameEntry"),
        choices: &[
            localized_choice("Common", "Off"),
            localized_choice("Common", "On"),
        ],
        inline: true,
    },
    SubRow {
        id: SubRowId::GameoverScreen,
        label: lookup_key("OptionsMachine", "GameoverScreen"),
        choices: &[
            localized_choice("Common", "Off"),
            localized_choice("Common", "On"),
        ],
        inline: true,
    },
    SubRow {
        id: SubRowId::WriteCurrentScreen,
        label: lookup_key("OptionsMachine", "WriteCurrentScreen"),
        choices: &[
            localized_choice("Common", "Off"),
            localized_choice("Common", "On"),
        ],
        inline: true,
    },
    SubRow {
        id: SubRowId::MenuMusic,
        label: lookup_key("OptionsMachine", "MenuMusic"),
        choices: &[
            localized_choice("Common", "Off"),
            localized_choice("Common", "On"),
        ],
        inline: true,
    },
    SubRow {
        id: SubRowId::Replays,
        label: lookup_key("OptionsMachine", "Replays"),
        choices: &[
            localized_choice("Common", "Off"),
            localized_choice("Common", "On"),
        ],
        inline: true,
    },
    SubRow {
        id: SubRowId::HeartRateMonitors,
        label: lookup_key("OptionsMachine", "HeartRateMonitors"),
        choices: &[
            localized_choice("Common", "Off"),
            localized_choice("Common", "On"),
        ],
        inline: true,
    },
    SubRow {
        id: SubRowId::PerPlayerGlobalOffsets,
        label: lookup_key("OptionsMachine", "PerPlayerGlobalOffsets"),
        choices: &[
            localized_choice("Common", "Off"),
            localized_choice("Common", "On"),
        ],
        inline: true,
    },
    SubRow {
        id: SubRowId::PackIniOffsets,
        label: lookup_key("OptionsMachine", "PackIniOffsets"),
        choices: &[
            localized_choice("Common", "No"),
            localized_choice("Common", "Yes"),
        ],
        inline: true,
    },
    SubRow {
        id: SubRowId::DefaultSyncOffset,
        label: lookup_key("OptionsMachine", "DefaultSyncOffset"),
        choices: &[
            localized_choice("OptionsMachine", "DefaultSyncOffsetNull"),
            localized_choice("OptionsMachine", "DefaultSyncOffsetItg"),
        ],
        inline: true,
    },
    SubRow {
        id: SubRowId::KeyboardFeatures,
        label: lookup_key("OptionsMachine", "KeyboardFeatures"),
        choices: &[
            localized_choice("Common", "Off"),
            localized_choice("Common", "On"),
        ],
        inline: true,
    },
    SubRow {
        id: SubRowId::VideoBgs,
        label: lookup_key("OptionsMachine", "VideoBGs"),
        choices: &[
            localized_choice("Common", "Off"),
            localized_choice("Common", "On"),
        ],
        inline: true,
    },
    SubRow {
        id: SubRowId::RandomBackgroundMode,
        label: lookup_key("OptionsMachine", "RandomMovies"),
        choices: &[
            localized_choice("Common", "Off"),
            localized_choice("OptionsMachine", "RandomMovies"),
        ],
        inline: true,
    },
    SubRow {
        id: SubRowId::VersionOverlay,
        label: lookup_key("OptionsMachine", "VersionOverlay"),
        choices: &[
            localized_choice("Common", "Off"),
            localized_choice("Common", "On"),
        ],
        inline: true,
    },
    SubRow {
        id: SubRowId::VersionOverlaySide,
        label: lookup_key("OptionsMachine", "VersionOverlaySide"),
        choices: &[
            localized_choice("OptionsMachine", "VersionOverlaySideLeft"),
            localized_choice("OptionsMachine", "VersionOverlaySideRight"),
        ],
        inline: true,
    },
    SubRow {
        id: SubRowId::ShowLocalIp,
        label: lookup_key("OptionsMachine", "ShowLocalIp"),
        choices: &[
            localized_choice("Common", "Off"),
            localized_choice("Common", "On"),
        ],
        inline: true,
    },
];

pub(in crate::screens::options) const MACHINE_OPTIONS_ITEMS: &[Item] = &[
    Item {
        id: ItemId::MchVisualStyle,
        name: lookup_key("OptionsMachine", "VisualStyle"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsMachineHelp",
            "VisualStyleHelp",
        ))],
    },
    Item {
        id: ItemId::MchThemeVariant,
        name: lookup_key("OptionsMachine", "ThemeVariant"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsMachineHelp",
            "ThemeVariantHelp",
        ))],
    },
    Item {
        id: ItemId::MchFont,
        name: lookup_key("OptionsMachine", "MachineFont"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsMachineHelp",
            "MachineFontHelp",
        ))],
    },
    Item {
        id: ItemId::MchBarColor,
        name: lookup_key("OptionsMachine", "BarColor"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsMachineHelp",
            "BarColorHelp",
        ))],
    },
    Item {
        id: ItemId::MchEvaluationStyle,
        name: lookup_key("OptionsMachine", "EvaluationStyle"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsMachineHelp",
            "EvaluationStyleHelp",
        ))],
    },
    Item {
        id: ItemId::MchSelectProfile,
        name: lookup_key("OptionsMachine", "SelectProfile"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsMachineHelp",
            "SelectProfileHelp",
        ))],
    },
    Item {
        id: ItemId::MchSelectColor,
        name: lookup_key("OptionsMachine", "SelectColor"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsMachineHelp",
            "SelectColorHelp",
        ))],
    },
    Item {
        id: ItemId::MchPreferredColor,
        name: lookup_key("OptionsMachine", "PreferredColor"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsMachineHelp",
            "PreferredColorHelp",
        ))],
    },
    Item {
        id: ItemId::MchSelectStyle,
        name: lookup_key("OptionsMachine", "SelectStyle"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsMachineHelp",
            "SelectStyleHelp",
        ))],
    },
    Item {
        id: ItemId::MchPreferredStyle,
        name: lookup_key("OptionsMachine", "PreferredStyle"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsMachineHelp",
            "PreferredStyleHelp",
        ))],
    },
    Item {
        id: ItemId::MchSelectPlayMode,
        name: lookup_key("OptionsMachine", "SelectPlayMode"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsMachineHelp",
            "SelectPlayModeHelp",
        ))],
    },
    Item {
        id: ItemId::MchPreferredMode,
        name: lookup_key("OptionsMachine", "PreferredMode"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsMachineHelp",
            "PreferredModeHelp",
        ))],
    },
    Item {
        id: ItemId::MchEvalSummary,
        name: lookup_key("OptionsMachine", "EvalSummary"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsMachineHelp",
            "EvalSummaryHelp",
        ))],
    },
    Item {
        id: ItemId::MchEasterEggs,
        name: lookup_key("OptionsMachine", "EasterEggs"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsMachineHelp",
            "EasterEggsHelp",
        ))],
    },
    Item {
        id: ItemId::MchChristmasMode,
        name: lookup_key("OptionsMachine", "ChristmasMode"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsMachineHelp",
            "ChristmasModeHelp",
        ))],
    },
    Item {
        id: ItemId::MchNiceSound,
        name: lookup_key("OptionsMachine", "NiceSound"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsMachineHelp",
            "NiceSoundHelp",
        ))],
    },
    Item {
        id: ItemId::MchNameEntry,
        name: lookup_key("OptionsMachine", "NameEntry"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsMachineHelp",
            "NameEntryHelp",
        ))],
    },
    Item {
        id: ItemId::MchGameoverScreen,
        name: lookup_key("OptionsMachine", "GameoverScreen"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsMachineHelp",
            "GameoverScreenHelp",
        ))],
    },
    Item {
        id: ItemId::MchWriteCurrentScreen,
        name: lookup_key("OptionsMachine", "WriteCurrentScreen"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsMachineHelp",
            "WriteCurrentScreenHelp",
        ))],
    },
    Item {
        id: ItemId::MchMenuMusic,
        name: lookup_key("OptionsMachine", "MenuMusic"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsMachineHelp",
            "MenuMusicHelp",
        ))],
    },
    Item {
        id: ItemId::MchReplays,
        name: lookup_key("OptionsMachine", "Replays"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsMachineHelp",
            "ReplaysHelp",
        ))],
    },
    Item {
        id: ItemId::MchHeartRateMonitors,
        name: lookup_key("OptionsMachine", "HeartRateMonitors"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsMachineHelp",
            "HeartRateMonitorsHelp",
        ))],
    },
    Item {
        id: ItemId::MchPerPlayerGlobalOffsets,
        name: lookup_key("OptionsMachine", "PerPlayerGlobalOffsets"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsMachineHelp",
            "PerPlayerGlobalOffsetsHelp",
        ))],
    },
    Item {
        id: ItemId::MchPackIniOffsets,
        name: lookup_key("OptionsMachine", "PackIniOffsets"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsMachineHelp",
            "PackIniOffsetsHelp",
        ))],
    },
    Item {
        id: ItemId::MchDefaultSyncOffset,
        name: lookup_key("OptionsMachine", "DefaultSyncOffset"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsMachineHelp",
            "DefaultSyncOffsetHelp",
        ))],
    },
    Item {
        id: ItemId::MchKeyboardFeatures,
        name: lookup_key("OptionsMachine", "KeyboardFeatures"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsMachineHelp",
            "KeyboardFeaturesHelp",
        ))],
    },
    Item {
        id: ItemId::MchVideoBgs,
        name: lookup_key("OptionsMachine", "VideoBGs"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsMachineHelp",
            "VideoBgsHelp",
        ))],
    },
    Item {
        id: ItemId::MchRandomBackgroundMode,
        name: lookup_key("OptionsMachine", "RandomMovies"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsMachineHelp",
            "RandomMoviesHelp",
        ))],
    },
    Item {
        id: ItemId::MchVersionOverlay,
        name: lookup_key("OptionsMachine", "VersionOverlay"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsMachineHelp",
            "VersionOverlayHelp",
        ))],
    },
    Item {
        id: ItemId::MchVersionOverlaySide,
        name: lookup_key("OptionsMachine", "VersionOverlaySide"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsMachineHelp",
            "VersionOverlaySideHelp",
        ))],
    },
    Item {
        id: ItemId::MchShowLocalIp,
        name: lookup_key("OptionsMachine", "ShowLocalIp"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsMachineHelp",
            "ShowLocalIpHelp",
        ))],
    },
    Item {
        id: ItemId::Exit,
        name: lookup_key("Options", "Exit"),
        help: &[HelpEntry::Paragraph(lookup_key(
            "OptionsHelp",
            "ExitSubHelp",
        ))],
    },
];

pub(in crate::screens::options) const VISUAL_STYLE_CHOICES: &[Choice] = &[
    literal_choice("❤"),
    literal_choice("↖"),
    literal_choice("🐻"),
    literal_choice("🦆"),
    literal_choice("😺"),
    literal_choice("🎃"),
    literal_choice("🌈"),
    literal_choice("⭐"),
    literal_choice("🤔"),
    literal_choice("🌀"),
    literal_choice("💪"),
];

pub(in crate::screens::options) const SRPG_VARIANT_CHOICES: &[Choice] = &[
    literal_choice("SRPG9"),
    literal_choice("SRPG10"),
    literal_choice("ECS15"),
];

pub(in crate::screens::options) const COLOR_CHOICES: &[Choice] = &[
    literal_choice("0"),
    literal_choice("1"),
    literal_choice("2"),
    literal_choice("3"),
    literal_choice("4"),
    literal_choice("5"),
    literal_choice("6"),
    literal_choice("7"),
    literal_choice("8"),
    literal_choice("9"),
    literal_choice("10"),
    literal_choice("11"),
];
