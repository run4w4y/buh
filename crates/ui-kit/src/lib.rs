//! Pure base UI components styled with semantic Tailwind design tokens.
//!
//! This crate intentionally has zero dependencies on application domain types or RPC logic.

// Dioxus `rsx!` macro expansions emit qualified paths on event handler closures.
#![allow(unused_qualifications)]

pub mod action_bar;
pub mod alert;
pub mod alert_dialog;
pub mod badge;
pub mod breadcrumb;
pub mod browser;
pub mod button;
pub mod card;
pub mod checkbox;
pub mod code_editor;
pub mod combobox;
pub mod command;
pub mod dropdown;
pub mod empty_state;
pub mod field;
pub mod filters;
mod floating;
pub mod hooks;
pub mod icon;
pub mod input;
pub mod input_group;
pub mod item;
pub mod kbd;
pub mod logic_flow;
pub mod navigation_guard;
pub mod popover;
pub mod resizable_split;
pub mod scroll_area;
pub mod segmented_bar;
pub mod select;
pub mod sheet;
pub mod sidebar;
pub mod skeleton;
pub mod spinner;
pub mod status_dot;
pub mod switch;
pub mod table;
pub mod tabs;
mod tag_group;
pub mod theme;
pub mod timestamp;
pub mod toast;
pub mod toolbar;
pub mod tooltip;

pub use action_bar::ActionBar;
pub use alert::{Alert, AlertVariant};
pub use alert_dialog::{
    AlertDialog, AlertDialogDescription, AlertDialogFooter, AlertDialogHeader, AlertDialogTitle,
};
pub use badge::{Badge, BadgeVariant};
pub use breadcrumb::{Breadcrumb, BreadcrumbItem, BreadcrumbSeparator};
pub use button::{Button, ButtonSize, ButtonVariant};
pub use card::{Card, CardContent, CardHeader, CardTitle};
pub use checkbox::Checkbox;
pub use code_editor::{
    CodeEditor, EditorAnalysis, EditorDiagnostic, EditorDocKind, EditorIdeConfig, EditorLanguage,
    EditorReveal, sync_dsl_worker_context,
};
pub use combobox::Combobox;
pub use command::{CommandEntry, CommandPalette};
pub use dropdown::{DropdownItem, DropdownMenu, DropdownSeparator};
pub use empty_state::EmptyState;
pub use field::{Field, FieldDescription, FieldError, FieldLabel};
pub use filters::{
    FilterBuilder, FilterChips, FilterField, FilterOption, FilterRule, FilterToggleButton,
    active_filter_count, decode_filters, encode_filters,
};
pub use hooks::{use_clipboard, use_grouped_history, use_media_query};
pub use icon::{Icon, IconName, IconSize};
pub use input::{Input, Label, Textarea};
pub use input_group::{
    AddonAlign, CopyInput, InputGroup, InputGroupAddon, InputGroupInput, PasswordInput,
};
pub use item::{Item, ItemActions, ItemContent, ItemMedia, ItemTitle};
pub use kbd::Kbd;
pub use logic_flow::{
    LogicClauseRow, LogicConnector, LogicConnectorKind, LogicGroup, LogicNode, LogicSpine,
    LogicThenBar,
};
pub use navigation_guard::{
    NavigationGuardMessages, NavigationGuardProvider, UnsavedChangesHandle,
    use_confirm_unsaved_changes, use_unsaved_changes,
};
pub use popover::{Popover, PopoverAlign};
pub use resizable_split::ResizableSplit;
pub use scroll_area::ScrollArea;
pub use segmented_bar::{BarSegment, SegmentedBar};
pub use select::{
    Select, SelectContent, SelectGroup, SelectOption, SelectPosition, SelectSize, SelectTrigger,
    SelectValue,
};
pub use sheet::{
    Sheet, SheetBody, SheetDescription, SheetFooter, SheetHeader, SheetSize, SheetTitle,
};
pub use sidebar::{
    AppShell, sidebar_child_item_class, sidebar_group_row_class, sidebar_item_class,
};
pub use skeleton::{Skeleton, TableSkeleton};
pub use spinner::{Spinner, SpinnerSize};
pub use status_dot::{StatusDot, StatusTone};
pub use switch::Switch;
pub use table::{
    ColumnOption, DataTable, DataTableColumnToggle, DataTablePagination, DataTableSortHead,
    DataTableToolbar, SortDirection, Table, TableBody, TableCell, TableHead, TableHeader, TableRow,
};
pub use tabs::{SegmentedTab, SegmentedTabs};
pub use theme::{
    THEME_INIT_SCRIPT, ThemeHandle, ThemePreference, ThemeToggle, use_theme, use_theme_provider,
};
pub use timestamp::Timestamp;
pub use toast::{Toaster, ToasterHandle, use_toaster, use_toaster_provider};
pub use toolbar::{ButtonGroup, ToggleGroup, ToggleGroupItem};
pub use tooltip::{Tooltip, TooltipSide};
