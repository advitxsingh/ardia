use ardia_state::WindowId;
use ardia_state::commands::Command;
use ardia_state::shortcuts::Modifiers;

use crate::host::UiHost;
use crate::window::browser_window::BrowserWindowView;
use crate::window::lost_screen::WindowSight;

pub fn brings_an_unseen_window_into_view(command: &str) -> bool {
    use Command::*;
    command == "closeWindow"
        || Command::parse_id(command).is_some_and(|(command, _)| {
            home(command) == CommandHome::Window
                && !matches!(
                    command,
                    NewWindow
                        | NewIncognitoWindow
                        | NewLittleArdia
                        | ToggleOpenLinksInLittleArdia
                        | ClearRecentlyClosed
                        | SetAppearance
                        | OpenSettings
                        | ManagePlugins
                        | ManageExtensions
                        | Autofill
                        | KeyboardShortcuts
                        | ImportBrowserData
                        | ShowOnboarding
                        | PluginInspector
                        | Hide
                        | HideOthers
                        | ShowAll
                        | Minimize
                )
        })
}

pub fn only_shows_an_unseen_window(command: &str) -> bool {
    use Command::*;
    command == "closeWindow"
        || Command::parse_id(command).is_some_and(|(command, _)| {
            matches!(
                command,
                CloseTab
                    | CloseWindow
                    | CloseAllTabs
                    | CloseDuplicateTabs
                    | CleanUpTabs
                    | CloseTabGroup
                    | ClosePeek
            )
        })
}

pub(crate) fn key_only_shows_the_window(
    host: &dyn UiHost,
    window_id: &WindowId,
    window: &gpui::Window,
    command: &str,
) -> bool {
    if !brings_an_unseen_window_into_view(command)
        || host.window_sight(window).sight != WindowSight::Hidden
    {
        return false;
    }
    ardia_telemetry::counts::count("unseen_window_shown_for_key");
    host.raise_window(window_id.clone());
    only_shows_an_unseen_window(command)
}

impl BrowserWindowView {
    pub(crate) fn run_key_command(
        &mut self,
        command: &str,
        modifiers: Option<Modifiers>,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if !key_only_shows_the_window(&*self.host, &self.window_id, window, command) {
            self.run_command_with_modifiers(command, modifiers, window, cx);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandHome {
    Window,
    App,
    Platform,
}

pub const APP_MENU_COMMANDS: &[&str] = &[
    "about",
    "checkForUpdates",
    "toggleKeepOnTop",
    "undo",
    "redo",
    "quit",
    "closeWindow",
];

pub fn home(command: Command) -> CommandHome {
    home_on(ardia_state::platform::Platform::current(), command)
}

pub fn home_on(platform: ardia_state::platform::Platform, command: Command) -> CommandHome {
    use Command::*;
    match command {
        Quit
        | ReopenClosedWindow
        | RestoreClosed
        | CopyDiagnostics
        | CopyLastFreeze
        | VideoTour
        | ReleaseNotes
        | TaskManager
        | CaretBrowsing
        | EmailPageLocation
        | MinimizeAll
        | ArrangeInFront
        | CaptureVisiblePage
        | CaptureFullPage
        | SearchWithLittleArdia => CommandHome::App,
        Undo | Redo
            if ardia_state::platform::PlatformProfile::for_os(platform)
                .capabilities
                .app_handles_undo_redo() =>
        {
            CommandHome::App
        }
        Undo | Redo | Cut | Copy | Paste | PasteAndMatchStyle | SelectAll => CommandHome::Platform,
        NewTab
        | NewWindow
        | NewIncognitoWindow
        | NewLittleArdia
        | ToggleOpenLinksInLittleArdia
        | ReopenClosedTab
        | ClearRecentlyClosed
        | FocusCommandBar
        | CloseTab
        | CloseAllTabs
        | CloseDuplicateTabs
        | Print
        | CopyUrl
        | CopyUrlAsMarkdown
        | FindInPage
        | FindNext
        | FindPrevious
        | HideElement
        | ShowHiddenElements
        | Capture
        | SetAppearance
        | Reload
        | ForceReload
        | ToggleTabLayout
        | SetTabLayout
        | ToggleSidebarSide
        | ToggleSidebar
        | ToggleCompactToolbar
        | TogglePinnedFold
        | OpenSplitPane
        | OpenSplitPaneBelow
        | UseSelectionForFind
        | FindAndReplace
        | JumpToSelection
        | FocusNextPane
        | FocusPreviousPane
        | MoveSplitPaneLeft
        | MoveSplitPaneRight
        | MoveSplitPaneUp
        | MoveSplitPaneDown
        | ToggleFullUrl
        | ToggleJavaScriptFromAppleEvents
        | ToggleAddressBar
        | ToggleMinimalism
        | Cast
        | ZoomReset
        | ZoomIn
        | ZoomOut
        | DevTools
        | ToggleDevTools
        | JavaScriptConsole
        | InspectElements
        | ViewSource
        | Back
        | Forward
        | NextTab
        | PreviousTab
        | SelectTab
        | SelectLastTab
        | TogglePin
        | TogglePinnedRow
        | DuplicateTab
        | MoveTabToProfile
        | MoveTabToWindow
        | BookmarkPage
        | AddBookmarkToFolder
        | OpenBookmark
        | AddFolderToSidebar
        | RestoreArcFolders
        | ToggleMute
        | TogglePageEngine
        | ToggleReader
        | ToggleAdaptiveDarkMode
        | ToggleAdaptiveDarkModeForSite
        | Downloads
        | MergeAllWindows
        | SwitchProfile
        | NextProfile
        | PreviousProfile
        | NewProfile
        | OpenSettings
        | ImportBrowserData
        | ShowHistory
        | ClearBrowsingData
        | ManageBookmarks
        | ExportBookmarks
        | BookmarkAllTabs
        | SetBookmarksBar
        | ToggleBookmarksBar
        | NewTabInGroup
        | NewGroupWithTabs
        | CleanUpTabs
        | TidyPins
        | SortTabs
        | SearchTabs
        | RenameTab
        | ChangeTabIcon
        | ReturnToPinnedUrl
        | TabSwitcher
        | Share
        | ReportProblem
        | KeyboardShortcuts
        | ShowOnboarding
        | ToolTour
        | OpenExtension
        | AddExtension
        | ManageExtensions
        | PinExtensions
        | ManagePlugins
        | PluginInspector
        | Autofill
        | OpenFile
        | SavePage
        | InstallPageAsApp
        | OpenInApp
        | PrintWithSystemDialog
        | Stop
        | MoveTabDown
        | MoveTabUp
        | CloseTabGroup
        | OpenProfileMenu
        | OpenPeekAsTab
        | ClosePeek
        | UndoClearTabs
        | Hide
        | HideOthers
        | ShowAll
        | CloseWindow
        | ToggleFullScreen
        | Minimize
        | Zoom => CommandHome::Window,
    }
}

pub fn home_of(id: &str) -> Option<CommandHome> {
    home_of_on(ardia_state::platform::Platform::current(), id)
}

pub fn home_of_on(platform: ardia_state::platform::Platform, id: &str) -> Option<CommandHome> {
    Command::parse_id(id).map(|(command, _)| home_on(platform, command))
}
