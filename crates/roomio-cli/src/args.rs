use clap::{Args, Parser, Subcommand, ValueEnum};
use roomio_core::Id;
use std::path::PathBuf;

/// Design interiors from the command line.
///
/// Every edit is saved at once and can be undone. If the project is open in the
/// app, changes show up there immediately.
///
/// Lengths accept units: 3.5m, 350cm, 3500mm, 11'6", 138in. A bare number means
/// centimetres, or inches in imperial projects. Points are written x,y; x grows
/// to the right and y grows down the plan. JSON always uses millimetres.
#[derive(Parser)]
#[command(name = "roomio", version, max_term_width = 100)]
pub struct Cli {
    /// Print results and errors as JSON
    #[arg(long, global = true)]
    pub json: bool,
    #[command(subcommand)]
    pub action: Action,
}

#[derive(Subcommand)]
pub enum Action {
    /// Create a project file
    New {
        file: PathBuf,
        #[arg(long)]
        name: Option<String>,
        /// Use feet and inches instead of metres
        #[arg(long)]
        imperial: bool,
        /// Ceiling height of the ground floor
        #[arg(long)]
        height: Option<String>,
    },
    /// Show rooms, walls, openings and furniture with their ids
    Show { file: PathBuf },
    /// Show what is selected in the app, if the project is open there
    ///
    /// Click something in the app to select it, or hold Ctrl and click to
    /// select several. To use the selection in another command:
    /// roomio rm home.roomio $(roomio selection home.roomio --ids)
    Selection {
        file: PathBuf,
        /// Print nothing but the ids, in the order they were picked
        #[arg(long)]
        ids: bool,
    },
    /// Run a batch of commands from a JSON file as one undo step ("-" reads stdin)
    Apply {
        file: PathBuf,
        #[arg(default_value = "-")]
        script: PathBuf,
    },
    /// Print the JSON schema of the commands that `apply` accepts
    Schema,
    /// Change project name, units or facade material
    Set {
        file: PathBuf,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        units: Option<Units>,
        #[arg(long)]
        facade: Option<String>,
    },
    /// Add or change floors (storeys)
    #[command(subcommand)]
    Floor(FloorAction),
    /// Draw, resize and restyle rooms
    #[command(subcommand)]
    Room(RoomAction),
    /// Draw and change single walls
    #[command(subcommand)]
    Wall(WallAction),
    /// Put a door in a wall
    Door(OpeningArgs),
    /// Put a window in a wall
    Window(OpeningArgs),
    /// Cut an empty opening in a wall
    Opening(OpeningArgs),
    /// Change a door, window or opening
    SetOpening {
        file: PathBuf,
        id: Id,
        /// Move to another wall
        #[arg(long)]
        wall: Option<Id>,
        #[command(flatten)]
        size: OpeningSize,
        /// Doors: put the hinge on the other end
        #[arg(long)]
        flip_hinge: Option<bool>,
        /// Doors: open to the other side of the wall
        #[arg(long)]
        flip_side: Option<bool>,
        /// Doors: shut it, or open it again with `false`
        #[arg(long)]
        closed: Option<bool>,
        /// Material of the frame; "" is the standard one again
        #[arg(long)]
        frame: Option<String>,
        /// Doors: material of the leaf; "" is the standard one again
        #[arg(long)]
        leaf: Option<String>,
        /// Doors: material of an upright strip beside the handle; "" removes it
        #[arg(long)]
        strip: Option<String>,
    },
    /// Place and change furniture
    #[command(subcommand)]
    Item(ItemAction),
    /// Delete objects of any kind by id
    Rm {
        file: PathBuf,
        #[arg(required = true)]
        ids: Vec<Id>,
    },
    /// Import, list and remove the furniture models of one project
    #[command(subcommand)]
    Model(ModelAction),
    /// Keep your own furniture models, for use in every project
    ///
    /// They show up in the app at once. Placing one copies it into the project.
    #[command(subcommand)]
    Library(LibraryAction),
    /// List and define materials
    #[command(subcommand)]
    Material(MaterialAction),
    /// Set the direction of the sunlight
    Sun {
        file: PathBuf,
        /// Degrees clockwise from the top of the plan
        #[arg(long, allow_negative_numbers = true)]
        azimuth: Option<f64>,
        /// Degrees above the horizon; it is dark and lamps are on below 8
        #[arg(long, allow_negative_numbers = true)]
        altitude: Option<f64>,
        /// Time of the day, instead of an altitude
        #[arg(long, conflicts_with = "altitude")]
        time: Option<Time>,
    },
    /// Balance the light and how pictures of it look, like a photographer
    ///
    /// Strengths are in percent of natural light. Shows all values when nothing
    /// is changed.
    Lighting {
        file: PathBuf,
        /// Start from a look; the other options then change it
        #[arg(long)]
        look: Option<Look>,
        /// When lamps are on
        #[arg(long)]
        lamps: Option<Lamps>,
        /// Strength of all lamps, 0 to 1000
        #[arg(long)]
        lamplight: Option<f64>,
        /// Strength of light straight from the sun, 0 to 1000; less is softer
        #[arg(long)]
        sunlight: Option<f64>,
        /// Strength of light from the rest of the sky, 0 to 1000
        #[arg(long)]
        skylight: Option<f64>,
        /// Brightness of the view from a window, 0 to 1000; lights nothing
        #[arg(long)]
        view: Option<f64>,
        /// Photographic stops, -5 to 5
        #[arg(long, allow_negative_numbers = true)]
        exposure: Option<f64>,
        /// Darker shadows and brighter lights, 0 to 100
        #[arg(long)]
        contrast: Option<f64>,
        /// How much bright things are held back, 0 to 100, so that white walls
        /// keep their shades
        #[arg(long)]
        highlights: Option<f64>,
        /// From -100, bluish, to 100, yellowish
        #[arg(long, allow_negative_numbers = true)]
        warmth: Option<f64>,
        /// Strength of colours, 0 to 200
        #[arg(long)]
        saturation: Option<f64>,
    },
    /// Choose what is outside the windows
    Surroundings { file: PathBuf, surroundings: Surroundings },
    /// Trace over an image of an existing plan
    #[command(subcommand)]
    PlanImage(PlanImageAction),
    /// Take a picture of the project in 3D
    ///
    /// Shows the whole building from above, unless --room or --eye puts the
    /// camera inside.
    Render {
        file: PathBuf,
        /// Where to write the PNG
        output: PathBuf,
        /// Pixels, e.g. 1600x1000
        #[arg(long, default_value = "1600x1000")]
        size: String,
        /// Stand in a corner of this room (id or name)
        #[arg(long, conflicts_with = "eye")]
        room: Option<String>,
        /// Stand at this point of the plan
        #[arg(long, allow_hyphen_values = true, requires = "toward")]
        eye: Option<String>,
        /// Look towards this point of the plan
        #[arg(long, allow_hyphen_values = true)]
        toward: Option<String>,
        /// Height of the camera above the floor, with --room or --eye
        #[arg(long, default_value = "1.6m")]
        eye_height: String,
        /// Degrees from the top to the bottom of the picture, 30 to 100, with
        /// --room or --eye; more shows more of a room
        #[arg(long, default_value_t = 60,
              value_parser = clap::value_parser!(u32).range(30..=100))]
        fov: u32,
        /// From outside: direction to look in, degrees clockwise from the top of the plan
        #[arg(long, default_value_t = -30.0, allow_negative_numbers = true)]
        direction: f32,
        /// From outside: degrees to look down; 90 is straight from above
        #[arg(long, default_value_t = 50.0)]
        down: f32,
        /// Brightness in photographic stops
        #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
        exposure: f32,
        /// Draw lines along the edges of everything, to tell objects apart
        #[arg(long)]
        outlines: bool,
        /// Follow the light as it bounces through the rooms; takes longer
        #[arg(long, conflicts_with = "outlines")]
        realistic: bool,
        /// Light the surfaces first, then draw them, like the app does while
        /// one walks around; no reflections
        #[arg(long, requires = "realistic")]
        baked: bool,
        /// Light paths per pixel of a realistic picture, or per spot with
        /// --baked; more take longer and leave less noise
        #[arg(long, default_value_t = 256, requires = "realistic",
              value_parser = clap::value_parser!(u32).range(1..=65536))]
        samples: u32,
        /// Show floors up to this one (id or name); all if left out
        #[arg(long)]
        floor: Option<String>,
    },
    /// Undo the last edit
    Undo {
        file: PathBuf,
        #[arg(long, default_value_t = 1)]
        steps: usize,
    },
    /// Redo what was undone
    Redo {
        file: PathBuf,
        #[arg(long, default_value_t = 1)]
        steps: usize,
    },
    /// Show or change the settings of the app, which apply to every project
    ///
    /// Without options, prints the current settings. Units belong to a project:
    /// see `roomio set --units`.
    Settings {
        #[arg(long)]
        theme: Option<Theme>,
        /// Snap to the grid while drawing and dragging
        #[arg(long)]
        grid: Option<bool>,
        /// Draw lines along the edges of everything in the 3D view
        #[arg(long)]
        outlines: Option<bool>,
        /// Follow the light as it bounces while the 3D view is still
        #[arg(long)]
        realistic: Option<bool>,
        /// Percent of the width and height of the 3D view at which that light
        /// is followed, 25 to 100; less is faster but not as sharp
        #[arg(long, value_parser = clap::value_parser!(u32).range(25..=100))]
        light_resolution: Option<u32>,
        /// How high above the floor one starts to walk in 3D, 10cm to 3m
        #[arg(long)]
        eye_height: Option<String>,
        /// Degrees from the top to the bottom of the 3D view while walking, 30
        /// to 100; more shows more of a room
        #[arg(long, value_parser = clap::value_parser!(u32).range(30..=100))]
        fov: Option<u32>,
    },
    /// Name, list and restore versions
    #[command(subcommand)]
    Version(VersionAction),
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Time {
    Day,
    Evening,
    Night,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Look {
    /// As one would see it
    Natural,
    /// Like in a magazine: soft daylight, all lamps on, deep shadows
    Studio,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Lamps {
    /// On while the sun is low
    Auto,
    On,
    Off,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Surroundings {
    /// Nothing but ground and sky
    Open,
    Garden,
    City,
    Sea,
    Hills,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Theme {
    Light,
    Dark,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Units {
    Metric,
    Imperial,
}

#[derive(Subcommand)]
pub enum FloorAction {
    /// Add a floor on top
    Add {
        file: PathBuf,
        #[arg(long)]
        name: Option<String>,
        /// Ceiling height
        #[arg(long)]
        height: Option<String>,
    },
    /// Change a floor's name or ceiling height
    Set {
        file: PathBuf,
        /// Id or name
        floor: String,
        #[arg(long)]
        name: Option<String>,
        /// Ceiling height
        #[arg(long)]
        height: Option<String>,
    },
}

#[derive(Args)]
pub struct PatchShape {
    /// Top left corner
    #[arg(long, allow_hyphen_values = true, requires = "size")]
    pub at: Option<String>,
    /// Width and depth, e.g. 2.4m,90cm
    #[arg(long, conflicts_with = "points", requires = "at")]
    pub size: Option<String>,
    /// Corners in order, e.g. 0,0 240,0 240,90 0,90
    #[arg(long, num_args = 3.., allow_hyphen_values = true)]
    pub points: Vec<String>,
}

#[derive(Subcommand)]
pub enum RoomAction {
    /// Draw a room; walls that already exist are shared
    ///
    /// Give --at and --size for a rectangle or --points for any other shape.
    /// Both describe the clear inside, unless --centerline is given.
    Add {
        file: PathBuf,
        /// Top left inside corner
        #[arg(long, allow_hyphen_values = true, default_value = "0,0")]
        at: String,
        /// Width and depth, e.g. 4m,3.2m
        #[arg(long, conflicts_with = "points", required_unless_present = "points")]
        size: Option<String>,
        /// Corners in order, e.g. 0,0 400,0 400,300 0,300
        #[arg(long, num_args = 3.., allow_hyphen_values = true)]
        points: Vec<String>,
        /// Measure to the middle of the walls, which makes neighbours line up
        #[arg(long)]
        centerline: bool,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        thickness: Option<String>,
        #[command(flatten)]
        floor: OnFloor,
    },
    /// Rename or restyle a room
    Set {
        file: PathBuf,
        /// Id or name
        room: String,
        #[arg(long)]
        name: Option<String>,
        /// Floor material
        #[arg(long)]
        floor: Option<String>,
        /// Wall material
        #[arg(long)]
        walls: Option<String>,
        /// Ceiling material
        #[arg(long)]
        ceiling: Option<String>,
    },
    /// Give part of the floor another surface
    ///
    /// Give --at and --size for a rectangle or --points for any other shape.
    /// What reaches into the walls is cut off. Remove it with `rm`.
    Patch {
        file: PathBuf,
        /// Id or name
        room: String,
        #[arg(long)]
        material: String,
        #[command(flatten)]
        shape: PatchShape,
    },
    /// Change the material or shape of a floor patch
    SetPatch {
        file: PathBuf,
        id: u32,
        #[arg(long)]
        material: Option<String>,
        #[command(flatten)]
        shape: PatchShape,
    },
    /// Set the inside width and depth by moving the right and bottom walls
    Resize {
        file: PathBuf,
        /// Id or name
        room: String,
        #[arg(long)]
        width: Option<String>,
        #[arg(long)]
        depth: Option<String>,
    },
    /// Move a room with everything in it
    Move {
        file: PathBuf,
        /// Id or name
        room: String,
        /// Distance, e.g. 1m,0
        #[arg(long, allow_hyphen_values = true)]
        by: String,
    },
}

#[derive(Subcommand)]
pub enum WallAction {
    /// Draw a wall between two points on its centre line
    Add {
        file: PathBuf,
        #[arg(long, allow_hyphen_values = true)]
        from: String,
        #[arg(long, allow_hyphen_values = true)]
        to: String,
        #[arg(long)]
        thickness: Option<String>,
        /// Lower than the ceiling
        #[arg(long)]
        height: Option<String>,
        #[command(flatten)]
        floor: OnFloor,
    },
    /// Change a wall
    Set {
        file: PathBuf,
        id: Id,
        #[arg(long)]
        thickness: Option<String>,
        /// 0 makes it reach the ceiling
        #[arg(long)]
        height: Option<String>,
        #[arg(long)]
        length: Option<String>,
    },
    /// Move a wall; connected walls follow
    Move {
        file: PathBuf,
        id: Id,
        #[arg(long, allow_hyphen_values = true)]
        by: String,
    },
    /// Move a corner where walls meet
    Corner {
        file: PathBuf,
        #[arg(long, allow_hyphen_values = true)]
        from: String,
        #[arg(long, allow_hyphen_values = true)]
        to: String,
        #[command(flatten)]
        floor: OnFloor,
    },
    /// Cut a wall in two, to make a new corner
    Split {
        file: PathBuf,
        id: Id,
        #[arg(long, allow_hyphen_values = true)]
        at: String,
    },
}

#[derive(Args)]
pub struct OnFloor {
    /// Id or name of the floor; the ground floor if left out
    #[arg(long)]
    pub floor: Option<String>,
}

#[derive(Args)]
pub struct OpeningArgs {
    pub file: PathBuf,
    /// Id of the wall
    #[arg(long)]
    pub wall: Id,
    #[command(flatten)]
    pub size: OpeningSize,
}

#[derive(Args)]
pub struct OpeningSize {
    /// Distance of the centre from the start of the wall (the middle if left out)
    #[arg(long)]
    pub offset: Option<String>,
    #[arg(long)]
    pub width: Option<String>,
    #[arg(long)]
    pub height: Option<String>,
    /// Height of the bottom edge above the floor
    #[arg(long)]
    pub sill: Option<String>,
}

#[derive(Subcommand)]
pub enum ItemAction {
    /// Place a model, see `roomio model list`
    Add {
        file: PathBuf,
        model: String,
        /// Centre of the footprint
        #[arg(long, allow_hyphen_values = true)]
        at: String,
        #[command(flatten)]
        look: ItemLook,
        #[command(flatten)]
        floor: OnFloor,
    },
    /// Change a placed item
    Set {
        file: PathBuf,
        id: Id,
        #[arg(long, allow_hyphen_values = true)]
        at: Option<String>,
        #[command(flatten)]
        look: ItemLook,
    },
}

#[derive(Args)]
pub struct ItemLook {
    /// Degrees, clockwise
    #[arg(long, allow_negative_numbers = true)]
    pub rotate: Option<f64>,
    /// Swap left and right, or put them back with `false`
    #[arg(long)]
    pub flipped: Option<bool>,
    /// Width, depth and height, e.g. 2m,90cm,80cm
    #[arg(long)]
    pub size: Option<String>,
    /// Height of the base above the floor; for hanging lamps, how far to let
    /// them down from the ceiling
    #[arg(long)]
    pub elevation: Option<String>,
    #[arg(long)]
    pub name: Option<String>,
    /// Replace the model's own materials ("" brings them back)
    #[arg(long)]
    pub material: Option<String>,
    /// Brightness of a lamp in lumens, 0 to switch it off
    #[arg(long)]
    pub light: Option<f64>,
}

#[derive(Subcommand)]
pub enum ModelAction {
    /// List the furniture that can be placed
    List { file: PathBuf },
    /// Import a GLB, glTF or OBJ file
    Add {
        file: PathBuf,
        #[command(flatten)]
        source: ModelSource,
    },
    /// Remove an imported model that is not placed anywhere
    Rm { file: PathBuf, key: String },
}

#[derive(Subcommand)]
pub enum LibraryAction {
    /// List your own models
    List,
    /// Add a GLB, glTF or OBJ file
    Add {
        #[command(flatten)]
        source: ModelSource,
        /// It hangs from the ceiling instead of standing on the floor
        #[arg(long)]
        hangs: bool,
    },
    /// Remove one of your models; projects that use it keep their copy
    Rm { key: String },
}

/// A file with a model and what to call it.
#[derive(Args)]
pub struct ModelSource {
    pub model: PathBuf,
    /// Short name used by other commands; made from the file name if left out
    #[arg(long)]
    pub key: Option<String>,
    #[arg(long)]
    pub name: Option<String>,
    #[arg(long)]
    pub category: Option<String>,
    /// The axis that points up in the file
    #[arg(long, default_value = "y")]
    pub up: Axis,
    /// Metres per unit in the file. GLB files use metres; OBJ is guessed
    #[arg(long)]
    pub scale: Option<f32>,
    /// It is a lamp of this many lumens; known already if it has glowing parts
    #[arg(long)]
    pub light: Option<f64>,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Axis {
    Y,
    Z,
}

#[derive(Subcommand)]
pub enum PlanImageAction {
    /// Put an image of a plan (PNG, JPEG) under a floor, replacing the last one
    Set {
        file: PathBuf,
        image: PathBuf,
        /// Where its top left corner goes
        #[arg(long, default_value = "0,0", allow_hyphen_values = true)]
        at: String,
        /// Real width of the whole image, if known; otherwise use `scale` next
        #[arg(long, default_value = "10m")]
        width: String,
        /// 0 is invisible, 1 is solid
        #[arg(long, default_value_t = 0.5)]
        opacity: f64,
        #[command(flatten)]
        on: OnFloor,
    },
    /// Scale the image by the real distance between two of its points
    Scale {
        file: PathBuf,
        #[arg(long, allow_hyphen_values = true)]
        from: String,
        #[arg(long, allow_hyphen_values = true)]
        to: String,
        #[arg(long)]
        length: String,
        /// The points are pixels of the image instead of places on the plan
        #[arg(long)]
        pixels: bool,
        #[command(flatten)]
        on: OnFloor,
    },
    /// Take the image away
    Rm {
        file: PathBuf,
        #[command(flatten)]
        on: OnFloor,
    },
}

#[derive(Subcommand)]
pub enum MaterialAction {
    /// List all materials
    List { file: PathBuf },
    /// Define a material, or redefine one of the project's own
    Add {
        file: PathBuf,
        /// Short name used by other commands, e.g. paint-rose
        key: String,
        /// #rrggbb; tints the texture if there is one
        #[arg(long, required_unless_present = "texture")]
        color: Option<String>,
        /// PNG or JPEG image to cover the surface with
        #[arg(long)]
        texture: Option<PathBuf>,
        /// Real width that one repeat of the texture covers
        #[arg(long)]
        tile: Option<String>,
        #[arg(long)]
        name: Option<String>,
        /// 0 is a mirror, 1 is chalk
        #[arg(long, default_value_t = 0.8)]
        roughness: f64,
        #[arg(long, default_value_t = 0.0)]
        metallic: f64,
    },
    /// Remove one of the project's own materials
    Rm { file: PathBuf, key: String },
}

#[derive(Subcommand)]
pub enum VersionAction {
    /// Mark the current state as a named version
    Save { file: PathBuf, name: String },
    /// List versions, or the whole edit history with --all
    List {
        file: PathBuf,
        #[arg(long)]
        all: bool,
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Go back to a version by its number or name; this can be undone
    Restore { file: PathBuf, version: String },
}
