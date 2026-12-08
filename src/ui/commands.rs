//! Everything the user can ask for from menus, toolbar, panels, shortcuts and
//! the canvas context menu. Collected during a frame, run by the app after.

use flowdraft::editor::{Align, Axis};
use flowdraft::model::{ConnectorPreset, Guide, ItemId, LineJumps, Routing, Shape, ShapeKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Select,
    Connector(Routing),
    /// Click to type a new text box (Ctrl+2).
    Text,
    /// Ctrl+click on a shape adds a connection point; select one and press Delete.
    ConnectionPoint,
}

/// Docked task panes on the right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    Format,
    SizePosition,
    ShapeData,
    Layers,
    /// Flowsheet check results and simulator messages.
    Flowsheet,
    /// The live log of the engine run.
    MessageLog,
    /// SimData data preparation & CSV import.
    Data,
    /// Process object tree, topology navigation, and Property | Value | Unit grid (R12).
    ProjectViewer,
}

impl Pane {
    pub const ALL: [Pane; 8] = [
        Pane::Format,
        Pane::SizePosition,
        Pane::ShapeData,
        Pane::Layers,
        Pane::Flowsheet,
        Pane::MessageLog,
        Pane::Data,
        Pane::ProjectViewer,
    ];

    pub fn title(&self) -> &'static str {
        match self {
            Pane::Format => "Format Shape",
            Pane::SizePosition => "Size & Position",
            Pane::ShapeData => "Shape Data",
            Pane::Layers => "Layers",
            Pane::Flowsheet => "Flowsheet Check",
            Pane::MessageLog => "Message Log",
            Pane::Data => "Data",
            Pane::ProjectViewer => "Project Viewer",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    New,
    Open,
    OpenRecent(usize),
    OpenExample,
    Save,
    SaveAs,
    ExportSvg,
    ExportPng,
    Exit,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    Duplicate,
    Delete,
    SelectAll,
    EditText,
    AddShape(ShapeKind),
    /// Add a copy of a template shape (stencil symbol) at the view centre.
    AddTemplate(Shape),
    /// Line type for new connectors (also restyles selected connectors).
    SetPreset(Option<ConnectorPreset>),
    ApplyPreset(ConnectorPreset),
    ReloadStencils,
    ChooseStencilFolder,
    BringToFront,
    SendToBack,
    Rotate(f32),
    Align(Align),
    Distribute(Axis),
    ZoomIn,
    ZoomOut,
    ZoomReset,
    ZoomFit,
    /// R24-E: zoom so the whole drawing shows, including anything off the page.
    ZoomFitAll,
    /// R24-E: grow the page (and move drawing left of / above it) so nothing is off the paper.
    EnlargePageToFit,
    AddPage,
    DuplicatePage(usize),
    DeletePage(usize),
    MovePage(usize, isize),
    SetTool(Tool),
    /// Open the Page Setup dialog.
    PageSetup,
    /// Show or hide the rulers.
    ToggleRulers,
    SetLineJumps(LineJumps),
    /// Show a background page under the current one (None clears it).
    SetBackground(Option<u64>),
    /// Add a page and make it a background page.
    AddBackgroundPage,
    /// Add a guide line (dragged out of a ruler).
    AddGuide(Guide),
    /// Move the guide at index (continuous drag).
    MoveGuide(usize, f32),
    /// Delete the guide at index.
    RemoveGuide(usize),
    Group,
    Ungroup,
    FlipHorizontal,
    FlipVertical,
    AutoAlignSpace,
    /// Pick up the selection's format; the next click paints it.
    FormatPainter,
    OpenFind,
    /// AutoConnect: add a connected shape next to a shape (direction 0-3: up, right, down, left).
    AutoConnect(ItemId, usize),
    InsertPicture,
    BordersAndTitles,
    ExportPdf,
    Print,
    ShowPane(Pane),
    TogglePanZoom,
    ToggleShapesWindow,
    ToggleTaskPane,
    ToggleGrid,
    ToggleGuides,
    TogglePageBreaks,
    /// FILE: the full-window backstage on one of its pages.
    OpenBackstage(super::backstage::Backstage),
    CloseBackstage,
    /// Quick style from the Shape Styles gallery (index into looks::QUICK_STYLES).
    ApplyQuickStyle(usize),
    /// Design theme + variant for every item on the page.
    ApplyTheme(usize, usize),
    /// Picture Tools: replace the selected picture's image.
    ChangePicture,
    /// Container Tools: fit the container around its members.
    FitContainer,
    SelectContainerContents,
    /// Review: save every shape's Shape Data as CSV.
    ShapeReport,
    TogglePresentation,
    /// Open the pane, or close it when it is the one showing.
    TogglePane(Pane),
    /// The Ruler & Grid dialog.
    RulerGrid,
    ZoomTo(f32),
    /// Draw new connectors as streams of this role (None = plain lines).
    SetStreamRole(Option<flowdraft::process::StreamRole>),
    CheckFlowsheet,
    ExportModel,
    ImportResults,
    ClearResults,
    RunSolver,
    /// R23-D: Solve only the active flowsheet page.
    RunSolverFlowsheet,
    /// R23-D: Solve the selected block (or stream).
    RunSolverSelection,
    /// Solve a specific block by ItemId.
    RunSolverTarget(u64),
    /// Start the external simulator on the selected block only (`Ctrl+F5`).
    RunSolverBlock,
    /// Ask the running engine to stop.
    AbortSolver,
    ComponentsDialog,
    /// The property environment (package, options) and the unit set.
    EnvironmentDialog,
    SetUnitSet(flowdraft::contract::UnitSetName),
    SolverSettings,
    /// Replace the diagram with one of the RiSol example flowsheets.
    OpenRisolExample(flowdraft::example::RisolExample),
    /// Insert a table of the stream results.
    InsertStreamTable,
    /// Toggle a single stream's result callout box.
    ToggleStreamCallout(u64),
    /// Toggle plain-text one-line boxed result value for a stream.
    ToggleStreamCalloutPlain(u64),
    /// R20: Scenario batch runner dialog.
    OpenScenarios,
    /// R20: Constrained SLSQP optimiser dialog.
    OpenOptimiser,
    /// R21: Engineering reports dialog.
    OpenReports,
    /// R21: Project options dialog.
    OpenProjectOptions,
    /// R22: Accessibility colour scheme.
    SetColorScheme(flowdraft::blocklook::ColorScheme),
    /// R22: Show/hide the `risol://` moniker address bar.
    ToggleMonikerBar,
    /// Open the New Simulation setup (Environment Package -> Components) then blank page.
    NewSimulation,
    /// Open or focus the non-modal Project Viewer window (`D4`).
    OpenProjectViewer,
}
