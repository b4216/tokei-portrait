//! uma_portrait — Phase 2 working Portrait Mode prototype for Umamusume Steam Global.
//!
//! Uses only trampoline-safe `retour::GenericDetour` hooks and pure replacements
//! verified against Steam Global's unpacked `GameAssembly.dll`.
//!
//! Hotkeys (when game window is focused):
//! - F9  : toggle Portrait Mode ON/OFF live
//! - F10 : toggle portrait aspect ratio between 3:4 (native center pane) and 9:16
//! - F11 : toggle Always-on-Top
//!
//! Exports `DllMain` only (intentionally does NOT export `hachimi_init`).

mod seh;

use retour::GenericDetour;
use std::ffi::{c_char, c_void, CStr, CString};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

type HMODULE = *mut c_void;
type Domain = *mut c_void;
type Thread = *mut c_void;
type Assembly = *mut c_void;
type Image = *mut c_void;
type Class = *mut c_void;
type Method = *const c_void;
type Field = *mut c_void;
type Object = *mut c_void;
type Il2CppType = *mut c_void;

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleA(lp_module_name: *const c_char) -> HMODULE;
    fn GetProcAddress(h_module: HMODULE, lp_proc_name: *const c_char) -> *mut c_void;
    fn GetModuleFileNameW(h_module: HMODULE, lp_filename: *mut u16, n_size: u32) -> u32;
    fn DisableThreadLibraryCalls(h_lib_module: HMODULE) -> i32;
    fn GetCurrentProcessId() -> u32;
}

#[link(name = "user32")]
extern "system" {
    fn FindWindowExW(
        hwnd_parent: isize,
        hwnd_child_after: isize,
        lpsz_class: *const u16,
        lpsz_window: *const u16,
    ) -> isize;
    fn GetWindowThreadProcessId(hwnd: isize, lpdw_process_id: *mut u32) -> u32;
    fn GetWindowRect(hwnd: isize, lp_rect: *mut WinRect) -> i32;
    fn GetClientRect(hwnd: isize, lp_rect: *mut WinRect) -> i32;
    fn SetWindowPos(hwnd: isize, hwnd_insert_after: isize, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
    fn GetWindowLongW(hwnd: isize, n_index: i32) -> i32;
    fn IsIconic(hwnd: isize) -> i32;
    fn IsZoomed(hwnd: isize) -> i32;
    fn IsWindowVisible(hwnd: isize) -> i32;
    fn ShowWindow(hwnd: isize, n_cmd_show: i32) -> i32;
    fn MonitorFromWindow(hwnd: isize, dw_flags: u32) -> isize;
    fn MonitorFromRect(lprc: *const WinRect, dw_flags: u32) -> isize;
    fn GetMonitorInfoW(h_monitor: isize, lpmi: *mut MonitorInfo) -> i32;
    fn SystemParametersInfoW(ui_action: u32, ui_param: u32, pv_param: *mut c_void, f_win_ini: u32) -> i32;
    fn GetAsyncKeyState(vkey: i32) -> i16;
    fn GetForegroundWindow() -> isize;
    fn PostMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> i32;
}

const SPI_GETWORKAREA: u32 = 0x0030;
const WM_SIZE: u32 = 0x0005;
const WM_ACTIVATE: u32 = 0x0006;
const WM_CLOSE: u32 = 0x0010;
const WM_ACTIVATEAPP: u32 = 0x001C;
const WM_GETMINMAXINFO: u32 = 0x0024;
const WM_WINDOWPOSCHANGING: u32 = 0x0046;
const WM_NCLBUTTONDBLCLK: u32 = 0x00A3;
const WM_SYSKEYDOWN: u32 = 0x0104;
const WM_SYSKEYUP: u32 = 0x0105;
const WM_SYSCOMMAND: u32 = 0x0112;
const WM_SIZING: u32 = 0x0214;
const WM_ENTERSIZEMOVE: u32 = 0x0231;
const WM_EXITSIZEMOVE: u32 = 0x0232;
const HTCAPTION: usize = 2;
const SW_RESTORE: i32 = 9;
const WM_APP_APPLY: u32 = 0x8001;
const WM_APP_TICK: u32 = 0x8002;
const WM_APP_SYNC_RES: u32 = 0x8003;
const WM_APP_TOPMOST: u32 = 0x8004;
const SC_MAXIMIZE: usize = 0xF030;
const HWND_TOPMOST: isize = -1;
const HWND_NOTOPMOST: isize = -2;
const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_HIDEWINDOW: u32 = 0x0080;
const GWL_STYLE: i32 = -16;
const WS_THICKFRAME: u32 = 0x0004_0000;
const MONITOR_DEFAULTTONEAREST: u32 = 2;
const VK_F9: i32 = 0x78;
const VK_F10: i32 = 0x79;
const VK_F11: i32 = 0x7A;

const WMSZ_LEFT: usize = 1;
const WMSZ_RIGHT: usize = 2;
const WMSZ_TOP: usize = 3;
const WMSZ_TOPLEFT: usize = 4;
const WMSZ_TOPRIGHT: usize = 5;
const WMSZ_BOTTOM: usize = 6;
const WMSZ_BOTTOMLEFT: usize = 7;
const WMSZ_BOTTOMRIGHT: usize = 8;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct WinRect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct WindowPos {
    hwnd: isize,
    hwnd_insert_after: isize,
    x: i32,
    y: i32,
    cx: i32,
    cy: i32,
    flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct WinPoint {
    x: i32,
    y: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct MinMaxInfo {
    pt_reserved: WinPoint,
    pt_max_size: WinPoint,
    pt_max_position: WinPoint,
    pt_min_track_size: WinPoint,
    pt_max_track_size: WinPoint,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct MonitorInfo {
    cb_size: u32,
    rc_monitor: WinRect,
    rc_work: WinRect,
    dw_flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct Rect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct Vec2 {
    x: f32,
    y: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct Vec3 {
    x: f32,
    y: f32,
    z: f32,
}

#[allow(dead_code)]
#[derive(Clone, Copy, Default, Debug)]
struct OrigRects {
    left: Option<Rect>,
    center: Option<Rect>,
    right: Option<Rect>,
    full: Option<Rect>,
}

static STARTED: AtomicBool = AtomicBool::new(false);
static T0: OnceLock<Instant> = OnceLock::new();
static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();
static LOG_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static CFG_PATH: OnceLock<PathBuf> = OnceLock::new();
static CFG_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static LAST_CFG_MTIME: OnceLock<Mutex<Option<std::time::SystemTime>>> = OnceLock::new();
static REAPPLY_RT_TICKS: AtomicI32 = AtomicI32::new(0);

static PORTRAIT_ENABLED: AtomicBool = AtomicBool::new(true);
static USE_9_16: AtomicBool = AtomicBool::new(true);
static ALWAYS_ON_TOP: AtomicBool = AtomicBool::new(false);
static TOPMOST_APPLIED: AtomicBool = AtomicBool::new(false);
static INITIAL_RECT_APPLIED: AtomicBool = AtomicBool::new(false);
static HAVE_CFG_LANDSCAPE: AtomicBool = AtomicBool::new(false);
static IS_VERTICAL: AtomicBool = AtomicBool::new(false);
static IN_ADJUST_SAFE_AREA: AtomicBool = AtomicBool::new(false);
static LAST_RT_W: AtomicI32 = AtomicI32::new(0);
static WIRED_HEADER: AtomicUsize = AtomicUsize::new(0);
static WIRED_SM_FOOTER: AtomicUsize = AtomicUsize::new(0);
static LOGGED_SMF_SETUP: AtomicBool = AtomicBool::new(false);
static WIRED_CIRCLE_CHAT: AtomicUsize = AtomicUsize::new(0);
static LOGGED_CC_UPDATE_ITEM_REQ: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Default, Debug)]
struct UiElemRect {
    anchored: Vec2,
    size_delta: Vec2,
}

#[derive(Clone, Copy, Default, Debug)]
struct CircleChatLayout {
    stamp: Option<UiElemRect>,
    item_req: Option<UiElemRect>,
    share: Option<UiElemRect>,
    input: Option<UiElemRect>,
}

static CC_ORIG_LAYOUT: OnceLock<Mutex<Option<(usize, CircleChatLayout)>>> = OnceLock::new();
static GAME_HWND: AtomicIsize = AtomicIsize::new(0);
static LAST_UI_MANAGER: AtomicUsize = AtomicUsize::new(0);
static LAST_UI_MANAGER_HANDLE: AtomicU32 = AtomicU32::new(0);
static APP_ACTIVE: AtomicBool = AtomicBool::new(true);
static FOCUS_COOLDOWN_UNTIL_MS: AtomicU64 = AtomicU64::new(0);
static LAST_SYNC_W: AtomicI32 = AtomicI32::new(0);
static LAST_SYNC_H: AtomicI32 = AtomicI32::new(0);
static LAST_SYNC_MS: AtomicU64 = AtomicU64::new(0);
static SAVED_PORTRAIT_X: AtomicI32 = AtomicI32::new(i32::MIN);
static SAVED_PORTRAIT_Y: AtomicI32 = AtomicI32::new(i32::MIN);
static SAVED_PORTRAIT_W: AtomicI32 = AtomicI32::new(0);
static SAVED_PORTRAIT_H: AtomicI32 = AtomicI32::new(0);
static SAVED_LANDSCAPE_X: AtomicI32 = AtomicI32::new(i32::MIN);
static SAVED_LANDSCAPE_Y: AtomicI32 = AtomicI32::new(i32::MIN);
static SAVED_LANDSCAPE_W: AtomicI32 = AtomicI32::new(1280);
static SAVED_LANDSCAPE_H: AtomicI32 = AtomicI32::new(720);
static IN_RESIZE_LOCK: AtomicBool = AtomicBool::new(false);
static IN_SIZEMOVE: AtomicBool = AtomicBool::new(false);
static SYNC_RES_PENDING: AtomicBool = AtomicBool::new(false);
static PSEUDO_MAXIMIZED: AtomicBool = AtomicBool::new(false);
static PRE_MAX_X: AtomicI32 = AtomicI32::new(0);
static PRE_MAX_Y: AtomicI32 = AtomicI32::new(0);
static PRE_MAX_W: AtomicI32 = AtomicI32::new(0);
static PRE_MAX_H: AtomicI32 = AtomicI32::new(0);

static ORIG_RECTS: OnceLock<OrigRects> = OnceLock::new();
static HANDLES: OnceLock<RuntimeHandles> = OnceLock::new();

type FnSetBlitRect = unsafe extern "C" fn(*mut c_void, i32, *const c_void);
type FnCreateRT = unsafe extern "C" fn(*mut c_void, *const c_void);
type FnUiDataSetEnable = unsafe extern "C" fn(*mut c_void, bool, *const c_void);
type FnGetTouchCamType = unsafe extern "C" fn(f32, *const c_void) -> i32;
type FnGetTouchOffsetX = unsafe extern "C" fn(i32, *const c_void) -> f32;
type FnKeepAspect = unsafe extern "C" fn(f32, f32, *const c_void);
type FnSetPreventReshape = unsafe extern "C" fn(bool, *const c_void);
type FnWndProc = unsafe extern "C" fn(isize, u32, usize, isize, *const c_void) -> isize;
type FnPushSteamDialog = unsafe extern "C" fn(*mut c_void, *mut c_void, *const c_void) -> bool;
type FnAdjustSplitTouch = unsafe extern "C" fn(*mut Vec2, *const c_void) -> i32;
type FnGallopMousePos = unsafe extern "C" fn(*mut Vec3, *const c_void) -> *mut Vec3;
type FnScreenGetWidth = unsafe extern "C" fn(*const c_void) -> i32;
type FnTapAdjustTouch = unsafe extern "C" fn(*mut c_void, *mut Vec3, *const c_void);
type FnHeaderInit = unsafe extern "C" fn(*mut c_void, *const c_void);
type FnHeaderShow = unsafe extern "C" fn(*mut c_void, *mut c_void, *const c_void);
type FnHeaderOnClickMenu = unsafe extern "C" fn(*mut c_void, *const c_void);
type FnSmFooterSetup = unsafe extern "C" fn(*mut c_void, *const c_void);
type FnSmFooterSetBtnEnable = unsafe extern "C" fn(*mut c_void, bool, bool, bool, bool, *const c_void);
type FnHomeMenuOpen = unsafe extern "C" fn(*mut c_void, *mut c_void, i32, i32, *const c_void);
type FnSmfOnClick = unsafe extern "C" fn(*mut c_void, *const c_void);
type FnSmLogPush = unsafe extern "C" fn(*mut c_void, i32, i32, *const c_void) -> *mut c_void;
type FnTopMenuSetupPos = unsafe extern "C" fn(*mut c_void, *const c_void);
type FnReserveRightDialog = unsafe extern "C" fn(*const c_void);
type FnInstantiateDialog = unsafe extern "C" fn(*mut c_void, *const c_void) -> *mut c_void;
type FnTitleOriMoveNext = unsafe extern "C" fn(*mut c_void, *const c_void) -> bool;
type FnCircleChatVoid = unsafe extern "C" fn(*mut c_void, *const c_void);
type FnDialogGetEnum = unsafe extern "C" fn(*mut c_void, *const c_void) -> i32;

static H_SET_BLIT_RECT: OnceLock<GenericDetour<FnSetBlitRect>> = OnceLock::new();
static H_CREATE_RT: OnceLock<GenericDetour<FnCreateRT>> = OnceLock::new();
static H_UIDATA_SET_ENABLE: OnceLock<GenericDetour<FnUiDataSetEnable>> = OnceLock::new();
static H_GET_TOUCH_CAM_TYPE: OnceLock<GenericDetour<FnGetTouchCamType>> = OnceLock::new();
static H_GET_TOUCH_OFFSET_X: OnceLock<GenericDetour<FnGetTouchOffsetX>> = OnceLock::new();
static H_KEEP_ASPECT: OnceLock<GenericDetour<FnKeepAspect>> = OnceLock::new();
static H_SET_PREVENT_RESHAPE: OnceLock<GenericDetour<FnSetPreventReshape>> = OnceLock::new();
static H_WNDPROC: OnceLock<GenericDetour<FnWndProc>> = OnceLock::new();
static H_PUSH_STEAM_DIALOG: OnceLock<GenericDetour<FnPushSteamDialog>> = OnceLock::new();
static H_ADJUST_SPLIT_TOUCH: OnceLock<GenericDetour<FnAdjustSplitTouch>> = OnceLock::new();
static H_GALLOP_MOUSE_POS: OnceLock<GenericDetour<FnGallopMousePos>> = OnceLock::new();
static H_SCREEN_GET_WIDTH: OnceLock<GenericDetour<FnScreenGetWidth>> = OnceLock::new();
static H_TAP_ADJUST_TOUCH: OnceLock<GenericDetour<FnTapAdjustTouch>> = OnceLock::new();
static H_HEADER_INIT: OnceLock<GenericDetour<FnHeaderInit>> = OnceLock::new();
static H_HEADER_SHOW: OnceLock<GenericDetour<FnHeaderShow>> = OnceLock::new();
static H_HEADER_ON_CLICK_MENU: OnceLock<GenericDetour<FnHeaderOnClickMenu>> = OnceLock::new();
static H_SMF_SETUP: OnceLock<GenericDetour<FnSmFooterSetup>> = OnceLock::new();
static H_SMF_SET_BTN_ENABLE: OnceLock<GenericDetour<FnSmFooterSetBtnEnable>> = OnceLock::new();
static H_HOME_MENU_OPEN: OnceLock<GenericDetour<FnHomeMenuOpen>> = OnceLock::new();
static H_SMF_ON_CLICK_LOG: OnceLock<GenericDetour<FnSmfOnClick>> = OnceLock::new();
static H_SMF_ON_CLICK_MENU: OnceLock<GenericDetour<FnSmfOnClick>> = OnceLock::new();
static H_SM_LOG_PUSH: OnceLock<GenericDetour<FnSmLogPush>> = OnceLock::new();
static H_TOPMENU_SETUP_POS: OnceLock<GenericDetour<FnTopMenuSetupPos>> = OnceLock::new();
static H_RESERVE_RIGHT_DIALOG: OnceLock<GenericDetour<FnReserveRightDialog>> = OnceLock::new();
static H_INSTANTIATE_DIALOG: OnceLock<GenericDetour<FnInstantiateDialog>> = OnceLock::new();
static H_TITLE_ORI_MOVENEXT: OnceLock<GenericDetour<FnTitleOriMoveNext>> = OnceLock::new();
static H_CC_INIT: OnceLock<GenericDetour<FnCircleChatVoid>> = OnceLock::new();
static H_CC_SETTING_PARTNER: OnceLock<GenericDetour<FnCircleChatVoid>> = OnceLock::new();
static H_CC_UPDATE_ITEM_REQ: OnceLock<GenericDetour<FnCircleChatVoid>> = OnceLock::new();
static H_CC_ON_CLICK_ITEM_REQ: OnceLock<GenericDetour<FnCircleChatVoid>> = OnceLock::new();
static H_DCIR_FORM_TYPE: OnceLock<GenericDetour<FnDialogGetEnum>> = OnceLock::new();
static H_DCIRT_FORM_TYPE: OnceLock<GenericDetour<FnDialogGetEnum>> = OnceLock::new();
static H_DCIRD_FORM_TYPE: OnceLock<GenericDetour<FnDialogGetEnum>> = OnceLock::new();

struct RuntimeHandles {
    runtime_invoke: Option<FnRuntimeInvoke>,
    field_static_get_value: Option<FnFieldStaticGetValue>,
    field_static_set_value: Option<FnFieldStaticSetValue>,
    gchandle_new_weakref: Option<FnGcHandleNewWeakRef>,
    gchandle_get_target: Option<FnGcHandleGetTarget>,
    gchandle_free: Option<FnGcHandleFree>,
    f_screen_is_vertical: Field,
    f_open_right_reserved: Field,
    screen_get_width_fn: unsafe extern "C" fn(*const c_void) -> i32,
    screen_get_width_m: Method,
    screen_get_height_fn: unsafe extern "C" fn(*const c_void) -> i32,
    screen_get_height_m: Method,
    screen_set_res_fn: Option<unsafe extern "C" fn(i32, i32, bool, *const c_void)>,
    screen_set_res_m: Method,
    cam_get_rect_fn: Option<unsafe extern "C" fn(*mut c_void, *mut Rect, *const c_void)>,
    cam_get_rect_m: Method,
    cam_set_rect_fn: Option<unsafe extern "C" fn(*mut c_void, *const Rect, *const c_void)>,
    cam_set_rect_m: Method,
    beh_set_enabled_fn: Option<unsafe extern "C" fn(*mut c_void, bool, *const c_void)>,
    beh_set_enabled_m: Method,
    steam_disable_cam_fn: Option<unsafe extern "C" fn(*mut c_void, *const c_void)>,
    steam_disable_cam_m: Method,
    ui_create_rt_fn: Option<unsafe extern "C" fn(*mut c_void, *const c_void)>,
    ui_create_rt_m: Method,
    ui_adjust_safe_area_fn: Option<unsafe extern "C" fn(*mut c_void, *const c_void)>,
    ui_adjust_safe_area_m: Method,
    set_prevent_reshape_fn: Option<FnSetPreventReshape>,
    set_prevent_reshape_m: Method,
    tex_get_width_m: Method,
    tex_get_height_m: Method,
    // TapEffect alignment handles
    input_mouse_pos_fn: Option<unsafe extern "C" fn(*mut Vec3, *const c_void)>,
    input_mouse_pos_m: Method,
    cam_pixel_w_fn: Option<unsafe extern "C" fn(*mut c_void, *const c_void) -> i32>,
    cam_pixel_w_m: Method,
    cam_pixel_h_fn: Option<unsafe extern "C" fn(*mut c_void, *const c_void) -> i32>,
    cam_pixel_h_m: Method,
    cam_s2w_fn: Option<unsafe extern "C" fn(*mut c_void, *const Vec3, i32, *mut Vec3, *const c_void)>,
    cam_s2w_m: Method,
    tf_inv_fn: Option<unsafe extern "C" fn(*mut c_void, *const Vec3, *mut Vec3, *const c_void)>,
    tf_inv_m: Method,
    // TapEffectController instance field offsets
    off_tap_cam: Option<usize>,
    off_tap_cam_tf: Option<usize>,
    // Menu / Footer live check & toggle handles
    comp_get_go_fn: Option<unsafe extern "C" fn(*mut c_void, *const c_void) -> *mut c_void>,
    comp_get_go_m: Method,
    go_active_self_fn: Option<unsafe extern "C" fn(*mut c_void, *const c_void) -> bool>,
    go_active_self_m: Method,
    go_set_active_fn: Option<unsafe extern "C" fn(*mut c_void, bool, *const c_void)>,
    go_set_active_m: Method,
    sel_set_interactable_fn: Option<unsafe extern "C" fn(*mut c_void, bool, *const c_void)>,
    sel_set_interactable_m: Method,
    steam_close_dialog_fn: Option<unsafe extern "C" fn(*mut c_void, *const c_void)>,
    steam_close_dialog_m: Method,
    steam_restore_band_fn: Option<unsafe extern "C" fn(*mut c_void, *const c_void)>,
    steam_restore_band_m: Method,
    ori_wrapper_set_fn: Option<unsafe extern "C" fn(*mut c_void, i32, *const c_void)>,
    ori_wrapper_set_m: Method,
    dhm_is_open_fn: Option<unsafe extern "C" fn(*const c_void) -> bool>,
    dhm_is_open_m: Method,
    dhm_clear_ref_fn: Option<unsafe extern "C" fn(*const c_void)>,
    dhm_clear_ref_m: Method,
    dm_is_show_dialog_fn: Option<unsafe extern "C" fn(*const c_void) -> bool>,
    dm_is_show_dialog_m: Method,
    // OnClick delegate wiring handles
    object_new: Option<FnObjectNew>,
    k_btn_callback: Class,
    callback_ctor_fn: Option<unsafe extern "C" fn(Object, Object, *const c_void, *const c_void)>,
    callback_ctor_m: Method,
    btn_set_on_click_fn: Option<unsafe extern "C" fn(*mut c_void, Object, *const c_void)>,
    btn_set_on_click_m: Method,
    m_hdr_on_click_menu: Method,
    m_smf_on_click_log: Method,
    m_smf_on_click_menu: Method,
    off_ui_header: Option<usize>,
    off_ui_sm_footer: Option<usize>,
    off_hdr_menu_btn: Option<usize>,
    off_smf_log_btn: Option<usize>,
    off_smf_menu_btn: Option<usize>,
    // UIManager instance field offsets
    off_ui_steam: Option<usize>,
    off_ui_blit_cam: Option<usize>,
    off_ui_texture: Option<usize>,
    off_ui_left_rect: Option<usize>,
    off_ui_center_rect: Option<usize>,
    off_ui_right_rect: Option<usize>,
    off_ui_full_rect: Option<usize>,
    // SteamUIManager instance field offsets
    off_steam_tex_arr: Option<usize>,
    // SteamUIManager+UIData instance field offsets
    off_uidata_blit_cam: Option<usize>,
    off_uidata_left_rect: Option<usize>,
    off_uidata_right_rect: Option<usize>,
    // CircleChat & RectTransform handles
    comp_get_tf_fn: Option<unsafe extern "C" fn(*mut c_void, *const c_void) -> *mut c_void>,
    comp_get_tf_m: Method,
    rt_get_anchored_fn: Option<unsafe extern "C" fn(*mut c_void, *mut Vec2, *const c_void)>,
    rt_get_anchored_m: Method,
    rt_set_anchored_fn: Option<unsafe extern "C" fn(*mut c_void, *const Vec2, *const c_void)>,
    rt_set_anchored_m: Method,
    rt_get_size_delta_fn: Option<unsafe extern "C" fn(*mut c_void, *mut Vec2, *const c_void)>,
    rt_get_size_delta_m: Method,
    rt_set_size_delta_fn: Option<unsafe extern "C" fn(*mut c_void, *const Vec2, *const c_void)>,
    rt_set_size_delta_m: Method,
    m_cc_on_click_item_req: Method,
    off_cc_item_req_btn: Option<usize>,
    off_cc_stamp_btn: Option<usize>,
    off_cc_share_btn: Option<usize>,
    off_cc_input: Option<usize>,
    off_cc_item_req_badge: Option<usize>,
    off_cc_is_toggle: Option<usize>,
}

// Raw IL2CPP MethodInfo pointers and resolved function pointers are immutable after init.
unsafe impl Send for RuntimeHandles {}
unsafe impl Sync for RuntimeHandles {}

fn exe_dir() -> PathBuf {
    let mut buf = vec![0u16; 1024];
    let len = unsafe { GetModuleFileNameW(std::ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32) };
    if len == 0 {
        return std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    }
    let s = String::from_utf16_lossy(&buf[..len as usize]);
    let p = PathBuf::from(s);
    p.parent().map(|d| d.to_path_buf()).unwrap_or_else(|| PathBuf::from("."))
}

fn init_log() {
    let p = exe_dir().join("uma_portrait.log");
    let _ = LOG_PATH.set(p.clone());
    let _ = T0.set(Instant::now());
    let _ = LOG_LOCK.set(Mutex::new(()));
    if let Ok(mut f) = File::create(&p) {
        let _ = writeln!(f, "[0.000s] uma_portrait Phase 2 starting (F9=toggle portrait, F10=3:4/9:16, F11=always-on-top)");
        let _ = f.flush();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Config {
    portrait_enabled: bool,
    use_9_16: bool,
    always_on_top: bool,
    portrait_x: Option<i32>,
    portrait_y: Option<i32>,
    portrait_w: Option<i32>,
    portrait_h: Option<i32>,
    landscape_x: Option<i32>,
    landscape_y: Option<i32>,
    landscape_w: Option<i32>,
    landscape_h: Option<i32>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            portrait_enabled: true,
            use_9_16: true,
            always_on_top: false,
            portrait_x: None,
            portrait_y: None,
            portrait_w: None,
            portrait_h: None,
            landscape_x: None,
            landscape_y: None,
            landscape_w: None,
            landscape_h: None,
        }
    }
}

impl Config {
    fn parse_bool(val: &str) -> Option<bool> {
        match val.to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => Some(true),
            "false" | "0" | "no" | "off" => Some(false),
            _ => None,
        }
    }

    fn parse(text: &str) -> Self {
        let mut cfg = Self::default();
        for raw_line in text.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let key = k.trim();
            let val = v.trim();
            match key {
                "portrait_enabled" => {
                    if let Some(b) = Self::parse_bool(val) {
                        cfg.portrait_enabled = b;
                    }
                }
                "aspect" => match val {
                    "9:16" => cfg.use_9_16 = true,
                    "3:4" => cfg.use_9_16 = false,
                    _ => {}
                },
                "always_on_top" => {
                    if let Some(b) = Self::parse_bool(val) {
                        cfg.always_on_top = b;
                    }
                }
                "portrait_x" => cfg.portrait_x = val.parse().ok(),
                "portrait_y" => cfg.portrait_y = val.parse().ok(),
                "portrait_w" => cfg.portrait_w = val.parse().ok(),
                "portrait_h" => cfg.portrait_h = val.parse().ok(),
                "landscape_x" => cfg.landscape_x = val.parse().ok(),
                "landscape_y" => cfg.landscape_y = val.parse().ok(),
                "landscape_w" => cfg.landscape_w = val.parse().ok(),
                "landscape_h" => cfg.landscape_h = val.parse().ok(),
                _ => {}
            }
        }
        cfg
    }

    fn serialize(&self) -> String {
        let mut out = String::new();
        out.push_str("# uma_portrait configuration (auto-saved)\n");
        out.push_str(&format!("portrait_enabled={}\n", self.portrait_enabled));
        out.push_str(&format!("aspect={}\n", if self.use_9_16 { "9:16" } else { "3:4" }));
        out.push_str(&format!("always_on_top={}\n", self.always_on_top));
        if let Some(v) = self.portrait_x {
            out.push_str(&format!("portrait_x={v}\n"));
        }
        if let Some(v) = self.portrait_y {
            out.push_str(&format!("portrait_y={v}\n"));
        }
        if let Some(v) = self.portrait_w {
            out.push_str(&format!("portrait_w={v}\n"));
        }
        if let Some(v) = self.portrait_h {
            out.push_str(&format!("portrait_h={v}\n"));
        }
        if let Some(v) = self.landscape_x {
            out.push_str(&format!("landscape_x={v}\n"));
        }
        if let Some(v) = self.landscape_y {
            out.push_str(&format!("landscape_y={v}\n"));
        }
        if let Some(v) = self.landscape_w {
            out.push_str(&format!("landscape_w={v}\n"));
        }
        if let Some(v) = self.landscape_h {
            out.push_str(&format!("landscape_h={v}\n"));
        }
        out
    }

    fn from_atomics() -> Self {
        let opt_pos = |a: &AtomicI32| {
            let v = a.load(Ordering::Relaxed);
            if v == i32::MIN { None } else { Some(v) }
        };
        let opt_dim = |a: &AtomicI32| {
            let v = a.load(Ordering::Relaxed);
            if v > 0 { Some(v) } else { None }
        };
        Self {
            portrait_enabled: PORTRAIT_ENABLED.load(Ordering::Relaxed),
            use_9_16: USE_9_16.load(Ordering::Relaxed),
            always_on_top: ALWAYS_ON_TOP.load(Ordering::Relaxed),
            portrait_x: opt_pos(&SAVED_PORTRAIT_X),
            portrait_y: opt_pos(&SAVED_PORTRAIT_Y),
            portrait_w: opt_dim(&SAVED_PORTRAIT_W),
            portrait_h: opt_dim(&SAVED_PORTRAIT_H),
            landscape_x: opt_pos(&SAVED_LANDSCAPE_X),
            landscape_y: opt_pos(&SAVED_LANDSCAPE_Y),
            landscape_w: if HAVE_CFG_LANDSCAPE.load(Ordering::Relaxed) {
                opt_dim(&SAVED_LANDSCAPE_W)
            } else {
                None
            },
            landscape_h: if HAVE_CFG_LANDSCAPE.load(Ordering::Relaxed) {
                opt_dim(&SAVED_LANDSCAPE_H)
            } else {
                None
            },
        }
    }
}

fn cfg_mtime() -> Option<std::time::SystemTime> {
    let p = CFG_PATH.get()?;
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

fn record_cfg_mtime() {
    let mt = cfg_mtime();
    let lock = LAST_CFG_MTIME.get_or_init(|| Mutex::new(None));
    if let Ok(mut g) = lock.lock() {
        *g = mt;
    }
}

fn load_config() {
    let p = exe_dir().join("uma_portrait.cfg");
    let _ = CFG_PATH.set(p.clone());
    let _ = CFG_LOCK.set(Mutex::new(()));
    let _ = LAST_CFG_MTIME.set(Mutex::new(None));
    match std::fs::read_to_string(&p) {
        Ok(text) => {
            let cfg = Config::parse(&text);
            PORTRAIT_ENABLED.store(cfg.portrait_enabled, Ordering::SeqCst);
            USE_9_16.store(cfg.use_9_16, Ordering::SeqCst);
            ALWAYS_ON_TOP.store(cfg.always_on_top, Ordering::SeqCst);
            if let Some(v) = cfg.portrait_x {
                SAVED_PORTRAIT_X.store(v, Ordering::Relaxed);
            }
            if let Some(v) = cfg.portrait_y {
                SAVED_PORTRAIT_Y.store(v, Ordering::Relaxed);
            }
            if let (Some(w), Some(h)) = (cfg.portrait_w, cfg.portrait_h) {
                if w >= 360 && h >= 480 {
                    SAVED_PORTRAIT_W.store(w, Ordering::Relaxed);
                    SAVED_PORTRAIT_H.store(h, Ordering::Relaxed);
                }
            }
            if let Some(v) = cfg.landscape_x {
                SAVED_LANDSCAPE_X.store(v, Ordering::Relaxed);
            }
            if let Some(v) = cfg.landscape_y {
                SAVED_LANDSCAPE_Y.store(v, Ordering::Relaxed);
            }
            if let (Some(w), Some(h)) = (cfg.landscape_w, cfg.landscape_h) {
                if w >= 640 && h >= 360 {
                    SAVED_LANDSCAPE_W.store(w, Ordering::Relaxed);
                    SAVED_LANDSCAPE_H.store(h, Ordering::Relaxed);
                    HAVE_CFG_LANDSCAPE.store(true, Ordering::Relaxed);
                }
            }
            record_cfg_mtime();
            log(&format!(
                "config loaded from {}: portrait={} aspect={} topmost={} portrait_rect=({:?},{:?},{:?}x{:?}) landscape_rect=({:?},{:?},{:?}x{:?})",
                p.display(),
                cfg.portrait_enabled,
                if cfg.use_9_16 { "9:16" } else { "3:4" },
                cfg.always_on_top,
                cfg.portrait_x,
                cfg.portrait_y,
                cfg.portrait_w,
                cfg.portrait_h,
                cfg.landscape_x,
                cfg.landscape_y,
                cfg.landscape_w,
                cfg.landscape_h,
            ));
        }
        Err(_) => {
            log(&format!("no config at {} (using defaults)", p.display()));
        }
    }
}

fn save_config() {
    let Some(p) = CFG_PATH.get() else { return };
    let lock = CFG_LOCK.get_or_init(|| Mutex::new(()));
    let cfg = Config::from_atomics();
    let content = cfg.serialize();
    if let Ok(_g) = lock.lock() {
        if let Err(e) = std::fs::write(p, content) {
            log(&format!("failed to save config to {}: {e}", p.display()));
        } else {
            record_cfg_mtime();
        }
    }
}

fn poll_external_config(hwnd: isize) {
    let Some(p) = CFG_PATH.get() else { return };
    let cur_mt = cfg_mtime();
    if cur_mt.is_none() {
        return;
    }
    let changed_mt = LAST_CFG_MTIME
        .get_or_init(|| Mutex::new(None))
        .lock()
        .map(|g| *g != cur_mt)
        .unwrap_or(false);
    if !changed_mt {
        return;
    }
    let lock = CFG_LOCK.get_or_init(|| Mutex::new(()));
    let Ok(_g) = lock.lock() else { return };
    let Ok(text) = std::fs::read_to_string(p) else { return };
    record_cfg_mtime();

    let cfg = Config::parse(&text);
    let prev_portrait = PORTRAIT_ENABLED.swap(cfg.portrait_enabled, Ordering::SeqCst);
    let prev_9_16 = USE_9_16.swap(cfg.use_9_16, Ordering::SeqCst);
    let prev_top = ALWAYS_ON_TOP.swap(cfg.always_on_top, Ordering::SeqCst);

    let reset_rects = cfg.portrait_w.is_none() && cfg.portrait_h.is_none() && cfg.portrait_x.is_none() && cfg.portrait_y.is_none();
    if reset_rects {
        SAVED_PORTRAIT_X.store(i32::MIN, Ordering::Relaxed);
        SAVED_PORTRAIT_Y.store(i32::MIN, Ordering::Relaxed);
        SAVED_PORTRAIT_W.store(0, Ordering::Relaxed);
        SAVED_PORTRAIT_H.store(0, Ordering::Relaxed);
        SAVED_LANDSCAPE_X.store(i32::MIN, Ordering::Relaxed);
        SAVED_LANDSCAPE_Y.store(i32::MIN, Ordering::Relaxed);
        HAVE_CFG_LANDSCAPE.store(false, Ordering::Relaxed);
    }

    if prev_portrait != cfg.portrait_enabled || prev_9_16 != cfg.use_9_16 || reset_rects {
        log(&format!(
            "config hot-reload: portrait={} aspect={} reset_rects={reset_rects}",
            cfg.portrait_enabled,
            if cfg.use_9_16 { "9:16" } else { "3:4" },
        ));
        unsafe { PostMessageW(hwnd, WM_APP_APPLY, 0, 0) };
    }
    if prev_top != cfg.always_on_top {
        log(&format!("config hot-reload: always_on_top={}", cfg.always_on_top));
        unsafe { PostMessageW(hwnd, WM_APP_TOPMOST, 0, 0) };
    }
}

fn clamp_pos_to_work_area(x: i32, y: i32, win_w: i32, win_h: i32, work: WinRect) -> (i32, i32) {
    let max_x = (work.right - win_w).max(work.left);
    let max_y = (work.bottom - win_h).max(work.top);
    (x.clamp(work.left, max_x), y.clamp(work.top, max_y))
}

fn log(msg: &str) {
    let Some(p) = LOG_PATH.get() else { return };
    let lock = LOG_LOCK.get_or_init(|| Mutex::new(()));
    let elapsed = T0.get().map(|t| t.elapsed().as_secs_f32()).unwrap_or(0.0);
    if let Ok(_g) = lock.lock() {
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(p) {
            let _ = writeln!(f, "[{elapsed:.3}s] {msg}");
            let _ = f.flush();
        }
    }
}

unsafe fn sym<T>(m: HMODULE, name: &[u8]) -> Option<T> {
    debug_assert_eq!(*name.last().unwrap(), 0);
    let p = GetProcAddress(m, name.as_ptr() as *const c_char);
    if p.is_null() {
        None
    } else {
        Some(std::mem::transmute_copy::<_, T>(&p))
    }
}

unsafe fn cstr(p: *const c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        CStr::from_ptr(p).to_string_lossy().into_owned()
    }
}

type FnDomainGet = unsafe extern "C" fn() -> Domain;
type FnThreadAttach = unsafe extern "C" fn(Domain) -> Thread;
type FnThreadDetach = unsafe extern "C" fn(Thread);
type FnDomainGetAssemblies = unsafe extern "C" fn(Domain, *mut usize) -> *const Assembly;
type FnAssemblyGetImage = unsafe extern "C" fn(Assembly) -> Image;
type FnClassFromName = unsafe extern "C" fn(Image, *const c_char, *const c_char) -> Class;
type FnClassGetName = unsafe extern "C" fn(Class) -> *const c_char;
type FnClassGetNestedTypes = unsafe extern "C" fn(Class, *mut *mut c_void) -> Class;
type FnClassGetMethodFromName = unsafe extern "C" fn(Class, *const c_char, i32) -> Method;
type FnClassGetMethods = unsafe extern "C" fn(Class, *mut *mut c_void) -> Method;
type FnMethodGetName = unsafe extern "C" fn(Method) -> *const c_char;
type FnMethodGetParamCount = unsafe extern "C" fn(Method) -> u32;
type FnMethodGetParam = unsafe extern "C" fn(Method, u32) -> Il2CppType;
type FnTypeGetName = unsafe extern "C" fn(Il2CppType) -> *mut c_char;
type FnClassGetFieldFromName = unsafe extern "C" fn(Class, *const c_char) -> Field;
type FnFieldGetOffset = unsafe extern "C" fn(Field) -> usize;
type FnFieldGetFlags = unsafe extern "C" fn(Field) -> i32;
type FnFieldStaticGetValue = unsafe extern "C" fn(Field, *mut c_void);
type FnFieldStaticSetValue = unsafe extern "C" fn(Field, *mut c_void);
type FnRuntimeClassInit = unsafe extern "C" fn(Class);
type FnRuntimeInvoke = unsafe extern "C" fn(Method, Object, *mut *mut c_void, *mut Object) -> Object;
type FnObjectNew = unsafe extern "C" fn(Class) -> Object;
type FnClassFromType = unsafe extern "C" fn(Il2CppType) -> Class;
type FnGcHandleNewWeakRef = unsafe extern "C" fn(Object, bool) -> u32;
type FnGcHandleGetTarget = unsafe extern "C" fn(u32) -> Object;
type FnGcHandleFree = unsafe extern "C" fn(u32);

struct Api {
    domain_get: FnDomainGet,
    thread_attach: FnThreadAttach,
    thread_detach: FnThreadDetach,
    domain_get_assemblies: FnDomainGetAssemblies,
    assembly_get_image: FnAssemblyGetImage,
    class_from_name: FnClassFromName,
    class_get_name: FnClassGetName,
    class_get_nested_types: Option<FnClassGetNestedTypes>,
    class_get_method_from_name: FnClassGetMethodFromName,
    class_get_methods: FnClassGetMethods,
    method_get_name: FnMethodGetName,
    method_get_param_count: FnMethodGetParamCount,
    method_get_param: Option<FnMethodGetParam>,
    type_get_name: Option<FnTypeGetName>,
    class_get_field_from_name: FnClassGetFieldFromName,
    field_get_offset: FnFieldGetOffset,
    field_get_flags: Option<FnFieldGetFlags>,
    field_static_get_value: Option<FnFieldStaticGetValue>,
    field_static_set_value: Option<FnFieldStaticSetValue>,
    runtime_class_init: Option<FnRuntimeClassInit>,
    runtime_invoke: Option<FnRuntimeInvoke>,
    object_new: Option<FnObjectNew>,
    class_from_type: Option<FnClassFromType>,
    gchandle_new_weakref: Option<FnGcHandleNewWeakRef>,
    gchandle_get_target: Option<FnGcHandleGetTarget>,
    gchandle_free: Option<FnGcHandleFree>,
}

impl Api {
    unsafe fn load(m: HMODULE) -> Result<Self, &'static str> {
        Ok(Self {
            domain_get: sym(m, b"il2cpp_domain_get\0").ok_or("missing il2cpp_domain_get")?,
            thread_attach: sym(m, b"il2cpp_thread_attach\0").ok_or("missing il2cpp_thread_attach")?,
            thread_detach: sym(m, b"il2cpp_thread_detach\0").ok_or("missing il2cpp_thread_detach")?,
            domain_get_assemblies: sym(m, b"il2cpp_domain_get_assemblies\0").ok_or("missing il2cpp_domain_get_assemblies")?,
            assembly_get_image: sym(m, b"il2cpp_assembly_get_image\0").ok_or("missing il2cpp_assembly_get_image")?,
            class_from_name: sym(m, b"il2cpp_class_from_name\0").ok_or("missing il2cpp_class_from_name")?,
            class_get_name: sym(m, b"il2cpp_class_get_name\0").ok_or("missing il2cpp_class_get_name")?,
            class_get_nested_types: sym(m, b"il2cpp_class_get_nested_types\0"),
            class_get_method_from_name: sym(m, b"il2cpp_class_get_method_from_name\0").ok_or("missing il2cpp_class_get_method_from_name")?,
            class_get_methods: sym(m, b"il2cpp_class_get_methods\0").ok_or("missing il2cpp_class_get_methods")?,
            method_get_name: sym(m, b"il2cpp_method_get_name\0").ok_or("missing il2cpp_method_get_name")?,
            method_get_param_count: sym(m, b"il2cpp_method_get_param_count\0").ok_or("missing il2cpp_method_get_param_count")?,
            method_get_param: sym(m, b"il2cpp_method_get_param\0"),
            type_get_name: sym(m, b"il2cpp_type_get_name\0"),
            class_get_field_from_name: sym(m, b"il2cpp_class_get_field_from_name\0").ok_or("missing il2cpp_class_get_field_from_name")?,
            field_get_offset: sym(m, b"il2cpp_field_get_offset\0").ok_or("missing il2cpp_field_get_offset")?,
            field_get_flags: sym(m, b"il2cpp_field_get_flags\0"),
            field_static_get_value: sym(m, b"il2cpp_field_static_get_value\0"),
            field_static_set_value: sym(m, b"il2cpp_field_static_set_value\0"),
            runtime_class_init: sym(m, b"il2cpp_runtime_class_init\0"),
            runtime_invoke: sym(m, b"il2cpp_runtime_invoke\0"),
            object_new: sym(m, b"il2cpp_object_new\0"),
            class_from_type: sym(m, b"il2cpp_class_from_type\0"),
            gchandle_new_weakref: sym(m, b"il2cpp_gchandle_new_weakref\0"),
            gchandle_get_target: sym(m, b"il2cpp_gchandle_get_target\0"),
            gchandle_free: sym(m, b"il2cpp_gchandle_free\0"),
        })
    }

    unsafe fn find_class(&self, dom: Domain, ns: &str, name: &str) -> Class {
        let Ok(c_ns) = CString::new(ns) else { return std::ptr::null_mut() };
        let Ok(c_nm) = CString::new(name) else { return std::ptr::null_mut() };
        let mut n_asm: usize = 0;
        let asms = (self.domain_get_assemblies)(dom, &mut n_asm);
        if asms.is_null() {
            return std::ptr::null_mut();
        }
        for i in 0..n_asm {
            let asm = *asms.add(i);
            if asm.is_null() {
                continue;
            }
            let img = (self.assembly_get_image)(asm);
            if img.is_null() {
                continue;
            }
            let k = (self.class_from_name)(img, c_ns.as_ptr(), c_nm.as_ptr());
            if !k.is_null() {
                return k;
            }
        }
        std::ptr::null_mut()
    }

    unsafe fn find_nested_class(&self, parent: Class, name: &str) -> Class {
        if parent.is_null() {
            return std::ptr::null_mut();
        }
        let Some(get_nested) = self.class_get_nested_types else {
            return std::ptr::null_mut();
        };
        let mut iter: *mut c_void = std::ptr::null_mut();
        loop {
            let nested = get_nested(parent, &mut iter);
            if nested.is_null() {
                break;
            }
            if cstr((self.class_get_name)(nested)) == name {
                return nested;
            }
        }
        std::ptr::null_mut()
    }

    unsafe fn method(&self, k: Class, name: &str, argc: i32) -> Method {
        if k.is_null() {
            return std::ptr::null();
        }
        let Ok(c_nm) = CString::new(name) else { return std::ptr::null() };
        (self.class_get_method_from_name)(k, c_nm.as_ptr(), argc)
    }

    unsafe fn method_ptr(&self, k: Class, name: &str, argc: i32) -> *const c_void {
        let m = self.method(k, name, argc);
        if m.is_null() {
            std::ptr::null()
        } else {
            *(m as *const *const c_void)
        }
    }

    unsafe fn method_ptr_of(m: Method) -> *const c_void {
        if m.is_null() {
            std::ptr::null()
        } else {
            *(m as *const *const c_void)
        }
    }

    unsafe fn find_method_param_type(&self, k: Class, name: &str, argc: u32, param_idx: u32, want_type: &str) -> Method {
        if k.is_null() {
            return std::ptr::null();
        }
        let (Some(m_param), Some(t_name)) = (self.method_get_param, self.type_get_name) else {
            return std::ptr::null();
        };
        let mut iter: *mut c_void = std::ptr::null_mut();
        loop {
            let m = (self.class_get_methods)(k, &mut iter);
            if m.is_null() {
                break;
            }
            if cstr((self.method_get_name)(m)) != name {
                continue;
            }
            if (self.method_get_param_count)(m) != argc {
                continue;
            }
            let pt = m_param(m, param_idx);
            if pt.is_null() {
                continue;
            }
            let tp = t_name(pt);
            if tp.is_null() {
                continue;
            }
            if CStr::from_ptr(tp).to_string_lossy() == want_type {
                return m;
            }
        }
        std::ptr::null()
    }

    /// Returns offset only if the field exists AND is non-static (`(flags & 0x0010) == 0`).
    unsafe fn instance_field_offset(&self, k: Class, name: &str) -> Option<usize> {
        if k.is_null() {
            return None;
        }
        let Ok(c_nm) = CString::new(name) else { return None };
        let f = (self.class_get_field_from_name)(k, c_nm.as_ptr());
        if f.is_null() {
            return None;
        }
        if let Some(get_flags) = self.field_get_flags {
            let flags = get_flags(f);
            // 0x0010 = FIELD_ATTRIBUTE_STATIC
            if (flags & 0x0010) != 0 {
                log(&format!("field {name} is static (flags=0x{flags:x}), skipping instance offset"));
                return None;
            }
        }
        Some((self.field_get_offset)(f))
    }
}

#[inline]
fn now_ms() -> u64 {
    T0.get().map(|t| t.elapsed().as_millis() as u64).unwrap_or(0)
}

#[inline]
fn in_focus_cooldown() -> bool {
    now_ms() < FOCUS_COOLDOWN_UNTIL_MS.load(Ordering::Relaxed)
}

unsafe fn set_last_ui_manager(ui: *mut c_void) {
    if ui.is_null() {
        if let Some(h) = HANDLES.get() {
            if let Some(free) = h.gchandle_free {
                let prev = LAST_UI_MANAGER_HANDLE.swap(0, Ordering::Relaxed);
                if prev != 0 {
                    free(prev);
                }
            }
        }
        LAST_UI_MANAGER.store(0, Ordering::Relaxed);
        return;
    }
    if let Some(h) = HANDLES.get() {
        if let (Some(new_w), Some(get_t), Some(free)) =
            (h.gchandle_new_weakref, h.gchandle_get_target, h.gchandle_free)
        {
            let cur_h = LAST_UI_MANAGER_HANDLE.load(Ordering::Relaxed);
            if LAST_UI_MANAGER.load(Ordering::Relaxed) == ui as usize
                && cur_h != 0
                && get_t(cur_h) == ui
            {
                return;
            }
            let next = new_w(ui, false);
            let prev = LAST_UI_MANAGER_HANDLE.swap(next, Ordering::Relaxed);
            if prev != 0 {
                free(prev);
            }
            LAST_UI_MANAGER.store(ui as usize, Ordering::Relaxed);
            return;
        }
    }
    LAST_UI_MANAGER.store(ui as usize, Ordering::Relaxed);
}

unsafe fn get_last_ui_manager() -> *mut c_void {
    if let Some(h) = HANDLES.get() {
        if let Some(get_t) = h.gchandle_get_target {
            let cur_h = LAST_UI_MANAGER_HANDLE.load(Ordering::Relaxed);
            if cur_h != 0 {
                let obj = get_t(cur_h);
                if obj.is_null() {
                    LAST_UI_MANAGER_HANDLE.store(0, Ordering::Relaxed);
                    LAST_UI_MANAGER.store(0, Ordering::Relaxed);
                    if let Some(free) = h.gchandle_free {
                        free(cur_h);
                    }
                }
                return obj;
            }
        }
    }
    LAST_UI_MANAGER.load(Ordering::Relaxed) as *mut c_void
}

#[inline]
fn portrait_active() -> bool {
    PORTRAIT_ENABLED.load(Ordering::Relaxed) && IS_VERTICAL.load(Ordering::Relaxed)
}

#[inline]
fn target_portrait_aspect() -> f32 {
    if USE_9_16.load(Ordering::Relaxed) {
        9.0 / 16.0
    } else {
        0.75
    }
}

#[inline]
fn portrait_rt_width() -> f32 {
    if USE_9_16.load(Ordering::Relaxed) {
        1080.0
    } else {
        1440.0
    }
}

unsafe fn read_screen_is_vertical() -> bool {
    if let Some(h) = HANDLES.get() {
        if let Some(get_static) = h.field_static_get_value {
            if !h.f_screen_is_vertical.is_null() {
                let mut v = false;
                get_static(h.f_screen_is_vertical, &mut v as *mut bool as *mut c_void);
                return v;
            }
        }
    }
    IS_VERTICAL.load(Ordering::Relaxed)
}

unsafe fn call_adjust_safe_area(ui: *mut c_void) {
    if ui.is_null() {
        return;
    }
    let Some(h) = HANDLES.get() else { return };
    let Some(adj) = h.ui_adjust_safe_area_fn else { return };
    if IN_ADJUST_SAFE_AREA.swap(true, Ordering::SeqCst) {
        return;
    }
    adj(ui, h.ui_adjust_safe_area_m);
    IN_ADJUST_SAFE_AREA.store(false, Ordering::SeqCst);
}

unsafe fn query_screen_size(h: &RuntimeHandles) -> (i32, i32) {
    let w = (h.screen_get_width_fn)(h.screen_get_width_m);
    let hh = (h.screen_get_height_fn)(h.screen_get_height_m);
    (w, hh)
}

unsafe fn compute_portrait_size(hwnd: isize) -> (i32, i32) {
    let work = if hwnd != 0 {
        monitor_work_area(hwnd)
    } else {
        let mut w = WinRect::default();
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut w as *mut WinRect as *mut c_void, 0) != 0 {
            w
        } else {
            WinRect { left: 0, top: 0, right: 1920, bottom: 1040 }
        }
    };
    let (dw, dh) = if hwnd != 0 { window_frame_delta(hwnd) } else { (16, 39) };
    let max_cw = ((work.right - work.left) - dw).max(360);
    let max_ch = ((work.bottom - work.top) - dh).max(480);
    let aspect = target_portrait_aspect();

    let sw = SAVED_PORTRAIT_W.load(Ordering::Relaxed);
    let sh = SAVED_PORTRAIT_H.load(Ordering::Relaxed);
    if sw >= 360 && sh >= 480 {
        let target_h = (sh.min(max_ch) as f32).max(480.0);
        let target_w = target_h * aspect;
        let (cw, ch) = if (target_w as i32) <= max_cw && (target_h as i32) <= max_ch {
            (
                (target_w.round() as i32).max(360) & !1,
                (target_h.round() as i32).max(480) & !1,
            )
        } else {
            fit_aspect_inside(max_cw, max_ch, aspect, 360.0, 480.0)
        };
        return (cw, ch);
    }

    let work_h = (work.bottom - work.top).max(600);
    let h = (((work_h as f32) * 0.88) as i32).clamp(640, 1080) & !3;
    let w = (((h as f32) * aspect) as i32).clamp(360, 1080) & !3;
    (w, h)
}

unsafe fn work_area_for_rect(x: i32, y: i32, win_w: i32, win_h: i32, fallback_hwnd: isize) -> WinRect {
    let rc = WinRect {
        left: x,
        top: y,
        right: x + win_w.max(1),
        bottom: y + win_h.max(1),
    };
    let mon = MonitorFromRect(&rc, MONITOR_DEFAULTTONEAREST);
    if mon != 0 {
        let mut mi = MonitorInfo {
            cb_size: std::mem::size_of::<MonitorInfo>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(mon, &mut mi) != 0 {
            return mi.rc_work;
        }
    }
    monitor_work_area(fallback_hwnd)
}

unsafe fn capture_current_window_rect(hwnd: isize) {
    if !is_resizable_window(hwnd) || PSEUDO_MAXIMIZED.load(Ordering::Relaxed) {
        return;
    }
    let mut wr = WinRect::default();
    let mut cr = WinRect::default();
    if GetWindowRect(hwnd, &mut wr) == 0 || GetClientRect(hwnd, &mut cr) == 0 {
        return;
    }
    let cw = cr.right - cr.left;
    let ch = cr.bottom - cr.top;
    if cw < 320 || ch < 320 {
        return;
    }
    if portrait_active() && cw < ch {
        SAVED_PORTRAIT_X.store(wr.left, Ordering::Relaxed);
        SAVED_PORTRAIT_Y.store(wr.top, Ordering::Relaxed);
        SAVED_PORTRAIT_W.store(cw, Ordering::Relaxed);
        SAVED_PORTRAIT_H.store(ch, Ordering::Relaxed);
    } else if !portrait_active() && cw > ch {
        SAVED_LANDSCAPE_X.store(wr.left, Ordering::Relaxed);
        SAVED_LANDSCAPE_Y.store(wr.top, Ordering::Relaxed);
        SAVED_LANDSCAPE_W.store(cw, Ordering::Relaxed);
        SAVED_LANDSCAPE_H.store(ch, Ordering::Relaxed);
        HAVE_CFG_LANDSCAPE.store(true, Ordering::Relaxed);
    }
}

unsafe fn apply_saved_window_pos(hwnd: isize, want_portrait: bool, cw: i32, ch: i32) {
    if !is_resizable_window(hwnd) {
        return;
    }
    let (sx, sy) = if want_portrait {
        (SAVED_PORTRAIT_X.load(Ordering::Relaxed), SAVED_PORTRAIT_Y.load(Ordering::Relaxed))
    } else {
        (SAVED_LANDSCAPE_X.load(Ordering::Relaxed), SAVED_LANDSCAPE_Y.load(Ordering::Relaxed))
    };
    if sx == i32::MIN || sy == i32::MIN {
        return;
    }
    let (dw, dh) = window_frame_delta(hwnd);
    let win_w = cw + dw;
    let win_h = ch + dh;
    let work = work_area_for_rect(sx, sy, win_w, win_h, hwnd);
    let (nx, ny) = clamp_pos_to_work_area(sx, sy, win_w, win_h, work);
    IN_RESIZE_LOCK.store(true, Ordering::SeqCst);
    SetWindowPos(hwnd, 0, nx, ny, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    IN_RESIZE_LOCK.store(false, Ordering::SeqCst);
}

unsafe fn apply_always_on_top(hwnd: isize) {
    if hwnd == 0 {
        return;
    }
    let insert_after = if ALWAYS_ON_TOP.load(Ordering::Relaxed) {
        HWND_TOPMOST
    } else {
        HWND_NOTOPMOST
    };
    SetWindowPos(
        hwnd,
        insert_after,
        0,
        0,
        0,
        0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
    );
    TOPMOST_APPLIED.store(true, Ordering::Relaxed);
}

unsafe fn set_prevent_reshape(val: bool) {
    let Some(h) = HANDLES.get() else { return };
    if let Some(d) = H_SET_PREVENT_RESHAPE.get() {
        d.call(val, h.set_prevent_reshape_m);
    } else if let Some(f) = h.set_prevent_reshape_fn {
        f(val, h.set_prevent_reshape_m);
    }
}

unsafe fn active_aspect_and_min() -> (f32, f32, f32) {
    if portrait_active() {
        let aspect = target_portrait_aspect();
        let min_ch: f32 = 320.0;
        let min_cw: f32 = (min_ch * aspect).round();
        (aspect, min_cw, min_ch)
    } else {
        let aspect: f32 = 16.0 / 9.0;
        let min_cw: f32 = 320.0;
        let min_ch: f32 = (min_cw / aspect).round();
        (aspect, min_cw, min_ch)
    }
}

unsafe fn is_resizable_window(hwnd: isize) -> bool {
    hwnd != 0
        && IsIconic(hwnd) == 0
        && IsWindowVisible(hwnd) != 0
        && ((GetWindowLongW(hwnd, GWL_STYLE) as u32) & WS_THICKFRAME) != 0
}

unsafe fn window_frame_delta(hwnd: isize) -> (i32, i32) {
    let mut wr = WinRect::default();
    let mut cr = WinRect::default();
    if GetWindowRect(hwnd, &mut wr) != 0 && GetClientRect(hwnd, &mut cr) != 0 {
        (
            ((wr.right - wr.left) - (cr.right - cr.left)).max(0),
            ((wr.bottom - wr.top) - (cr.bottom - cr.top)).max(0),
        )
    } else {
        (0, 0)
    }
}

unsafe fn monitor_work_area(hwnd: isize) -> WinRect {
    let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    if mon != 0 {
        let mut mi = MonitorInfo {
            cb_size: std::mem::size_of::<MonitorInfo>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(mon, &mut mi) != 0 {
            return mi.rc_work;
        }
    }
    let mut work = WinRect::default();
    if SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut work as *mut WinRect as *mut c_void, 0) != 0 {
        return work;
    }
    WinRect { left: 0, top: 0, right: 1920, bottom: 1040 }
}

fn fit_aspect_inside(max_cw: i32, max_ch: i32, aspect: f32, min_cw: f32, min_ch: f32) -> (i32, i32) {
    let avail_w = (max_cw as f32).max(min_cw);
    let avail_h = (max_ch as f32).max(min_ch);
    let (cw_f, ch_f) = if avail_w / avail_h > aspect {
        (avail_h * aspect, avail_h)
    } else {
        (avail_w, avail_w / aspect)
    };
    let cw = (cw_f.round() as i32).max(min_cw as i32) & !1;
    let ch = (ch_f.round() as i32).max(min_ch as i32) & !1;
    (cw, ch)
}

unsafe fn max_aspect_client_size(hwnd: isize) -> (i32, i32, i32, i32, WinRect) {
    let work = monitor_work_area(hwnd);
    let (dw, dh) = window_frame_delta(hwnd);
    let (aspect, min_cw, min_ch) = active_aspect_and_min();
    let avail_w = ((work.right - work.left) - dw).max(min_cw as i32);
    let avail_h = ((work.bottom - work.top) - dh).max(min_ch as i32);
    let (lim_cw, lim_ch) = fit_aspect_inside(avail_w, avail_h, aspect, min_cw, min_ch);
    (lim_cw, lim_ch, dw, dh, work)
}

#[allow(clippy::too_many_arguments)]
fn enforce_sizing_rect(
    edge: usize,
    r: &mut WinRect,
    dw: i32,
    dh: i32,
    aspect: f32,
    min_cw: f32,
    min_ch: f32,
    lim_cw: i32,
    lim_ch: i32,
) {
    let cw = ((r.right - r.left) - dw) as f32;
    let ch = ((r.bottom - r.top) - dh) as f32;
    let max_w = (lim_cw as f32).max(min_cw);
    let max_h = (lim_ch as f32).max(min_ch);

    let (ncw_f, nch_f) = match edge {
        WMSZ_LEFT | WMSZ_RIGHT => {
            let mut ncw = cw.clamp(min_cw, max_w);
            let mut nch = (ncw / aspect).clamp(min_ch, max_h);
            ncw = (nch * aspect).clamp(min_cw, max_w);
            (ncw, nch)
        }
        WMSZ_TOP | WMSZ_BOTTOM => {
            let mut nch = ch.clamp(min_ch, max_h);
            let mut ncw = (nch * aspect).clamp(min_cw, max_w);
            nch = (ncw / aspect).clamp(min_ch, max_h);
            (ncw, nch)
        }
        WMSZ_TOPLEFT | WMSZ_TOPRIGHT | WMSZ_BOTTOMLEFT | WMSZ_BOTTOMRIGHT => {
            if (cw / aspect) > ch {
                let mut ncw = cw.clamp(min_cw, max_w);
                let mut nch = (ncw / aspect).clamp(min_ch, max_h);
                ncw = (nch * aspect).clamp(min_cw, max_w);
                (ncw, nch)
            } else {
                let mut nch = ch.clamp(min_ch, max_h);
                let mut ncw = (nch * aspect).clamp(min_cw, max_w);
                nch = (ncw / aspect).clamp(min_ch, max_h);
                (ncw, nch)
            }
        }
        _ => return,
    };

    let nw = ((ncw_f.round() as i32).clamp(min_cw as i32, lim_cw.max(min_cw as i32)) & !1) + dw;
    let nh = ((nch_f.round() as i32).clamp(min_ch as i32, lim_ch.max(min_ch as i32)) & !1) + dh;

    match edge {
        WMSZ_LEFT => {
            r.left = r.right - nw;
            r.bottom = r.top + nh;
        }
        WMSZ_RIGHT => {
            r.right = r.left + nw;
            r.bottom = r.top + nh;
        }
        WMSZ_TOP => {
            r.top = r.bottom - nh;
            r.right = r.left + nw;
        }
        WMSZ_BOTTOM => {
            r.bottom = r.top + nh;
            r.right = r.left + nw;
        }
        WMSZ_TOPLEFT | WMSZ_TOPRIGHT | WMSZ_BOTTOMLEFT | WMSZ_BOTTOMRIGHT => {
            if edge == WMSZ_TOPLEFT || edge == WMSZ_BOTTOMLEFT {
                r.left = r.right - nw;
            } else {
                r.right = r.left + nw;
            }
            if edge == WMSZ_TOPLEFT || edge == WMSZ_TOPRIGHT {
                r.top = r.bottom - nh;
            } else {
                r.bottom = r.top + nh;
            }
        }
        _ => {}
    }
}

unsafe fn enforce_window_aspect_guard(hwnd: isize) {
    if !APP_ACTIVE.load(Ordering::Relaxed)
        || in_focus_cooldown()
        || GetForegroundWindow() != hwnd
        || IN_SIZEMOVE.load(Ordering::Relaxed)
        || IN_RESIZE_LOCK.load(Ordering::Relaxed)
        || !is_resizable_window(hwnd)
    {
        return;
    }

    if IsZoomed(hwnd) != 0 {
        IN_RESIZE_LOCK.store(true, Ordering::SeqCst);
        ShowWindow(hwnd, SW_RESTORE);
        let (lim_cw, lim_ch, dw, dh, work) = max_aspect_client_size(hwnd);
        let nw = lim_cw + dw;
        let nh = lim_ch + dh;
        let x = work.left + ((work.right - work.left) - nw) / 2;
        let y = work.top + ((work.bottom - work.top) - nh) / 2;
        SetWindowPos(hwnd, 0, x, y, nw, nh, SWP_NOZORDER | SWP_NOACTIVATE);
        PSEUDO_MAXIMIZED.store(true, Ordering::Relaxed);
        IN_RESIZE_LOCK.store(false, Ordering::SeqCst);
        log(&format!(
            "enforce_window_aspect_guard: un-maximized -> {lim_cw}x{lim_ch} @ ({x},{y})"
        ));
        sync_unity_resolution(hwnd);
        return;
    }

    let mut cr = WinRect::default();
    if GetClientRect(hwnd, &mut cr) == 0 {
        return;
    }
    let cw = cr.right - cr.left;
    let ch = cr.bottom - cr.top;
    if cw < 160 || ch < 160 {
        return;
    }
    let (aspect, min_cw, min_ch) = active_aspect_and_min();
    let (lim_cw, lim_ch, dw, dh, _work) = max_aspect_client_size(hwnd);
    if (((cw as f32) / (ch as f32)) - aspect).abs() > 0.01 || cw > lim_cw + 4 || ch > lim_ch + 4 {
        let (ncw, nch) = fit_aspect_inside(cw.min(lim_cw), ch.min(lim_ch), aspect, min_cw, min_ch);
        IN_RESIZE_LOCK.store(true, Ordering::SeqCst);
        SetWindowPos(
            hwnd,
            0,
            0,
            0,
            ncw + dw,
            nch + dh,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        IN_RESIZE_LOCK.store(false, Ordering::SeqCst);
        log(&format!(
            "enforce_window_aspect_guard: snapped {cw}x{ch} -> {ncw}x{nch}"
        ));
        sync_unity_resolution(hwnd);
    } else if let Some(h) = HANDLES.get() {
        let (uw, uh) = query_screen_size(h);
        if (uw - cw).abs() > 2 || (uh - ch).abs() > 2 {
            sync_unity_resolution(hwnd);
        }
    }
}

unsafe fn sync_unity_resolution(hwnd: isize) {
    if !APP_ACTIVE.load(Ordering::Relaxed)
        || in_focus_cooldown()
        || !is_resizable_window(hwnd)
        || IN_RESIZE_LOCK.load(Ordering::Relaxed)
    {
        return;
    }
    let Some(h) = HANDLES.get() else { return };
    let Some(set_res) = h.screen_set_res_fn else { return };
    let mut cr = WinRect::default();
    if GetClientRect(hwnd, &mut cr) == 0 {
        return;
    }
    let cw = cr.right - cr.left;
    let ch = cr.bottom - cr.top;
    if cw < 320 || ch < 320 {
        return;
    }
    let now = now_ms();
    if cw == LAST_SYNC_W.load(Ordering::Relaxed)
        && ch == LAST_SYNC_H.load(Ordering::Relaxed)
        && now.saturating_sub(LAST_SYNC_MS.load(Ordering::Relaxed)) < 500
    {
        return;
    }
    let (uw, uh) = query_screen_size(h);
    if (uw - cw).abs() > 2 || (uh - ch).abs() > 2 {
        LAST_SYNC_W.store(cw, Ordering::Relaxed);
        LAST_SYNC_H.store(ch, Ordering::Relaxed);
        LAST_SYNC_MS.store(now, Ordering::Relaxed);
        IN_RESIZE_LOCK.store(true, Ordering::SeqCst);
        log(&format!("sync_unity_resolution: ({uw}x{uh}) -> ({cw}x{ch})"));
        set_res(cw, ch, false, h.screen_set_res_m);
        IN_RESIZE_LOCK.store(false, Ordering::SeqCst);
    }
}

unsafe fn toggle_aspect_maximize(hwnd: isize) {
    if !is_resizable_window(hwnd) {
        return;
    }
    let (aspect, min_cw, min_ch) = active_aspect_and_min();
    let (dw, dh) = window_frame_delta(hwnd);
    let work = monitor_work_area(hwnd);

    let (nx, ny, cw, ch) = if !PSEUDO_MAXIMIZED.load(Ordering::Relaxed) {
        let mut wr = WinRect::default();
        if GetWindowRect(hwnd, &mut wr) != 0 {
            PRE_MAX_X.store(wr.left, Ordering::Relaxed);
            PRE_MAX_Y.store(wr.top, Ordering::Relaxed);
            PRE_MAX_W.store(wr.right - wr.left, Ordering::Relaxed);
            PRE_MAX_H.store(wr.bottom - wr.top, Ordering::Relaxed);
        }
        PSEUDO_MAXIMIZED.store(true, Ordering::Relaxed);
        let (cw, ch) = fit_aspect_inside(
            (work.right - work.left) - dw,
            (work.bottom - work.top) - dh,
            aspect,
            min_cw,
            min_ch,
        );
        let nw = cw + dw;
        let nh = ch + dh;
        let x = work.left + ((work.right - work.left) - nw) / 2;
        let y = work.top + ((work.bottom - work.top) - nh) / 2;
        log(&format!("toggle_aspect_maximize: maximize -> {cw}x{ch} @ ({x},{y})"));
        (x, y, cw, ch)
    } else {
        PSEUDO_MAXIMIZED.store(false, Ordering::Relaxed);
        let pw = PRE_MAX_W.load(Ordering::Relaxed);
        let ph = PRE_MAX_H.load(Ordering::Relaxed);
        let (cw, ch) = if pw > dw && ph > dh {
            fit_aspect_inside(pw - dw, ph - dh, aspect, min_cw, min_ch)
        } else if portrait_active() {
            compute_portrait_size(hwnd)
        } else {
            (
                SAVED_LANDSCAPE_W.load(Ordering::Relaxed).max(640),
                SAVED_LANDSCAPE_H.load(Ordering::Relaxed).max(360),
            )
        };
        let x = PRE_MAX_X.load(Ordering::Relaxed);
        let y = PRE_MAX_Y.load(Ordering::Relaxed);
        log(&format!("toggle_aspect_maximize: restore -> {cw}x{ch} @ ({x},{y})"));
        (x, y, cw, ch)
    };

    IN_RESIZE_LOCK.store(true, Ordering::SeqCst);
    SetWindowPos(hwnd, 0, nx, ny, cw + dw, ch + dh, SWP_NOZORDER | SWP_NOACTIVATE);
    if let Some(h) = HANDLES.get() {
        if let Some(set_res) = h.screen_set_res_fn {
            set_res(cw, ch, false, h.screen_set_res_m);
        }
    }
    IN_RESIZE_LOCK.store(false, Ordering::SeqCst);
    if ALWAYS_ON_TOP.load(Ordering::Relaxed) {
        apply_always_on_top(hwnd);
    }
}

unsafe fn apply_window_size(want_portrait: bool) {
    let Some(h) = HANDLES.get() else { return };
    let Some(set_res) = h.screen_set_res_fn else { return };
    let hwnd = GAME_HWND.load(Ordering::Relaxed);

    PSEUDO_MAXIMIZED.store(false, Ordering::Relaxed);
    set_prevent_reshape(want_portrait);

    let (uw, uh) = query_screen_size(h);
    let mut resized = false;
    let (target_w, target_h) = if !want_portrait {
        if !HAVE_CFG_LANDSCAPE.load(Ordering::Relaxed) {
            if uw >= 960 && uh >= 540 && uw > uh {
                SAVED_LANDSCAPE_W.store(uw, Ordering::Relaxed);
                SAVED_LANDSCAPE_H.store(uh, Ordering::Relaxed);
                apply_saved_window_pos(hwnd, false, uw, uh);
                INITIAL_RECT_APPLIED.store(true, Ordering::SeqCst);
                if ALWAYS_ON_TOP.load(Ordering::Relaxed) && hwnd != 0 {
                    apply_always_on_top(hwnd);
                }
                return;
            }
            if uw > uh && uw >= 640 && uh >= 360 {
                apply_saved_window_pos(hwnd, false, uw, uh);
                INITIAL_RECT_APPLIED.store(true, Ordering::SeqCst);
                if ALWAYS_ON_TOP.load(Ordering::Relaxed) && hwnd != 0 {
                    apply_always_on_top(hwnd);
                }
                return;
            }
        }
        let lw = SAVED_LANDSCAPE_W.load(Ordering::Relaxed).max(640);
        let lh = SAVED_LANDSCAPE_H.load(Ordering::Relaxed).max(360);
        if (uw, uh) != (lw, lh) {
            log(&format!("apply_window_size(landscape): ({uw}x{uh}) -> ({lw}x{lh})"));
            IN_RESIZE_LOCK.store(true, Ordering::SeqCst);
            set_res(lw, lh, false, h.screen_set_res_m);
            IN_RESIZE_LOCK.store(false, Ordering::SeqCst);
            resized = true;
        }
        (lw, lh)
    } else {
        if !HAVE_CFG_LANDSCAPE.load(Ordering::Relaxed) && uw >= 960 && uh >= 540 && uw > uh {
            SAVED_LANDSCAPE_W.store(uw, Ordering::Relaxed);
            SAVED_LANDSCAPE_H.store(uh, Ordering::Relaxed);
        }
        let (pw, ph) = compute_portrait_size(hwnd);
        if pw >= 360 && ph >= 480 && (uw, uh) != (pw, ph) {
            log(&format!(
                "apply_window_size(portrait {}): ({uw}x{uh}) -> ({pw}x{ph})",
                if USE_9_16.load(Ordering::Relaxed) { "9:16" } else { "3:4" }
            ));
            SAVED_PORTRAIT_W.store(pw, Ordering::Relaxed);
            SAVED_PORTRAIT_H.store(ph, Ordering::Relaxed);
            IN_RESIZE_LOCK.store(true, Ordering::SeqCst);
            if is_resizable_window(hwnd) {
                let (dw, dh) = window_frame_delta(hwnd);
                SetWindowPos(
                    hwnd,
                    0,
                    0,
                    0,
                    pw + dw,
                    ph + dh,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            set_res(pw, ph, false, h.screen_set_res_m);
            IN_RESIZE_LOCK.store(false, Ordering::SeqCst);
            resized = true;
        }
        (pw, ph)
    };

    if want_portrait || resized || !INITIAL_RECT_APPLIED.swap(true, Ordering::SeqCst) {
        apply_saved_window_pos(hwnd, want_portrait, target_w, target_h);
    }
    INITIAL_RECT_APPLIED.store(true, Ordering::SeqCst);
    if ALWAYS_ON_TOP.load(Ordering::Relaxed) && hwnd != 0 {
        apply_always_on_top(hwnd);
    }
}

unsafe fn read_rect(obj: *mut c_void, off: Option<usize>) -> Option<Rect> {
    let o = off?;
    Some(*((obj as *const u8).add(o) as *const Rect))
}

unsafe fn write_rect(obj: *mut c_void, off: Option<usize>, r: Rect) {
    if let Some(o) = off {
        *((obj as *mut u8).add(o) as *mut Rect) = r;
    }
}

unsafe fn set_uidata_blit_cams_enabled(h: &RuntimeHandles, steam_ui: *mut c_void, enabled: bool) {
    let (Some(arr_off), Some(cam_off), Some(set_en)) =
        (h.off_steam_tex_arr, h.off_uidata_blit_cam, h.beh_set_enabled_fn)
    else {
        return;
    };
    let arr = *((steam_ui as *const u8).add(arr_off) as *const *mut c_void);
    if arr.is_null() {
        return;
    }
    let len = (*((arr as *const u8).add(0x18) as *const usize)).min(4);
    for i in 0..len {
        let uidata = *((arr as *const u8).add(0x20 + i * 8) as *const *mut c_void);
        if uidata.is_null() {
            continue;
        }
        let cam = *((uidata as *const u8).add(cam_off) as *const *mut c_void);
        if !cam.is_null() {
            set_en(cam, enabled, h.beh_set_enabled_m);
        }
    }
}

unsafe fn compute_portrait_center_rect(h: &RuntimeHandles) -> (Rect, i32, i32) {
    let (uw, uh) = query_screen_size(h);
    let eff_aspect = target_portrait_aspect();
    let rect = Rect {
        x: 0.0,
        y: 0.0,
        w: 1920.0,
        h: 1920.0 / eff_aspect,
    };
    (rect, uw, uh)
}

unsafe fn apply_ui_state(ui: *mut c_void, want_portrait: bool) {
    if ui.is_null() {
        return;
    }
    let Some(h) = HANDLES.get() else { return };

    let orig = ORIG_RECTS.get_or_init(|| {
        let o = OrigRects {
            left: read_rect(ui, h.off_ui_left_rect),
            center: read_rect(ui, h.off_ui_center_rect),
            right: read_rect(ui, h.off_ui_right_rect),
            full: read_rect(ui, h.off_ui_full_rect),
        };
        log(&format!("captured orig UIManager rects: {o:?}"));
        o
    });

    if want_portrait {
        let zero = Rect { x: 0.0, y: 0.0, w: 0.0, h: 0.0 };
        let (center_px, _uw, _uh) = compute_portrait_center_rect(h);
        let full_uv = Rect { x: 0.0, y: 0.0, w: 1.0, h: 1.0 };
        write_rect(ui, h.off_ui_left_rect, zero);
        write_rect(ui, h.off_ui_right_rect, zero);
        write_rect(ui, h.off_ui_center_rect, center_px);

        if let (Some(cam_off), Some(set_rect)) = (h.off_ui_blit_cam, h.cam_set_rect_fn) {
            let cam = *((ui as *const u8).add(cam_off) as *const *mut c_void);
            if !cam.is_null() {
                set_rect(cam, &full_uv, h.cam_set_rect_m);
            }
        }

        if let Some(steam_off) = h.off_ui_steam {
            let steam_ui = *((ui as *const u8).add(steam_off) as *const *mut c_void);
            if !steam_ui.is_null() {
                if let Some(dis) = h.steam_disable_cam_fn {
                    dis(steam_ui, h.steam_disable_cam_m);
                }
                set_uidata_blit_cams_enabled(h, steam_ui, false);
            }
        }
        sync_portrait_buttons(ui, true);
    } else {
        if let Some(r) = orig.left {
            write_rect(ui, h.off_ui_left_rect, r);
        }
        if let Some(r) = orig.center {
            write_rect(ui, h.off_ui_center_rect, r);
        }
        if let Some(r) = orig.right {
            write_rect(ui, h.off_ui_right_rect, r);
        }
        if let Some(steam_off) = h.off_ui_steam {
            let steam_ui = *((ui as *const u8).add(steam_off) as *const *mut c_void);
            if !steam_ui.is_null() && IS_VERTICAL.load(Ordering::Relaxed) {
                set_uidata_blit_cams_enabled(h, steam_ui, true);
                if let Some(d) = H_SET_BLIT_RECT.get() {
                    d.call(ui, 1, std::ptr::null()); // ScreenOrientation.Portrait
                }
                if let Some(create_rt) = h.ui_create_rt_fn {
                    create_rt(ui, h.ui_create_rt_m);
                }
            }
        }
        sync_portrait_buttons(ui, false);
    }
}

unsafe fn read_ui_texture_size(ui: *mut c_void) -> Option<(i32, i32)> {
    let h = HANDLES.get()?;
    if ui.is_null() {
        return None;
    }
    let (tex_off, inv) = (h.off_ui_texture?, h.runtime_invoke?);
    let tex = *((ui as *const u8).add(tex_off) as *const *mut c_void);
    if tex.is_null() || h.tex_get_width_m.is_null() || h.tex_get_height_m.is_null() {
        return None;
    }
    let mut exc_w: Object = std::ptr::null_mut();
    let mut exc_h: Object = std::ptr::null_mut();
    let ow = inv(h.tex_get_width_m, tex, std::ptr::null_mut(), &mut exc_w);
    let oh = inv(h.tex_get_height_m, tex, std::ptr::null_mut(), &mut exc_h);
    if !ow.is_null() && exc_w.is_null() && !oh.is_null() && exc_h.is_null() {
        let tw = *((ow as *const u8).add(0x10) as *const i32);
        let th = *((oh as *const u8).add(0x10) as *const i32);
        Some((tw, th))
    } else {
        None
    }
}

unsafe fn is_unity_alive(obj: *mut c_void) -> bool {
    !obj.is_null() && *((obj as *const u8).add(0x10) as *const usize) != 0
}

unsafe fn set_component_go_active(h: &RuntimeHandles, comp: *mut c_void, active: bool) -> bool {
    if !is_unity_alive(comp) {
        return false;
    }
    let (Some(get_go), Some(set_act)) = (h.comp_get_go_fn, h.go_set_active_fn) else {
        return false;
    };
    let go = get_go(comp, h.comp_get_go_m);
    if !is_unity_alive(go) {
        return false;
    }
    set_act(go, active, h.go_set_active_m);
    true
}

unsafe fn get_component_active_self(h: &RuntimeHandles, comp: *mut c_void) -> String {
    if !is_unity_alive(comp) {
        return "dead".to_string();
    }
    match (h.comp_get_go_fn, h.go_active_self_fn) {
        (Some(get_go), Some(get_act)) => {
            let go = get_go(comp, h.comp_get_go_m);
            if !is_unity_alive(go) {
                "go_null".to_string()
            } else {
                format!("{}", get_act(go, h.go_active_self_m))
            }
        }
        _ => "?".to_string(),
    }
}

unsafe fn set_selectable_interactable(h: &RuntimeHandles, comp: *mut c_void, val: bool) {
    if !is_unity_alive(comp) {
        return;
    }
    if let Some(f) = h.sel_set_interactable_fn {
        f(comp, val, h.sel_set_interactable_m);
    }
}

unsafe fn wire_button_on_click(
    h: &RuntimeHandles,
    btn: *mut c_void,
    target: *mut c_void,
    target_method: Method,
    label: &str,
) -> bool {
    if !is_unity_alive(btn)
        || !is_unity_alive(target)
        || target_method.is_null()
        || h.k_btn_callback.is_null()
    {
        return false;
    }
    let (Some(obj_new), Some(ctor), Some(set_click)) =
        (h.object_new, h.callback_ctor_fn, h.btn_set_on_click_fn)
    else {
        return false;
    };
    let action = obj_new(h.k_btn_callback);
    if action.is_null() {
        return false;
    }
    ctor(action, target, target_method, h.callback_ctor_m);
    set_click(btn, action, h.btn_set_on_click_m);
    log(&format!("wired {label}: btn={btn:p} target={target:p}"));
    true
}

unsafe fn sync_portrait_buttons(ui: *mut c_void, want_portrait: bool) {
    if ui.is_null() {
        return;
    }
    let Some(h) = HANDLES.get() else { return };

    // Header._menuButton (always read via GC-rooted UIManager field)
    if let (Some(off_hdr), Some(off_btn)) = (h.off_ui_header, h.off_hdr_menu_btn) {
        let hdr = *((ui as *const u8).add(off_hdr) as *const *mut c_void);
        if !want_portrait {
            WIRED_HEADER.store(0, Ordering::Relaxed);
        }
        if is_unity_alive(hdr) {
            let btn = *((hdr as *const u8).add(off_btn) as *const *mut c_void);
            if want_portrait && WIRED_HEADER.load(Ordering::Relaxed) != hdr as usize {
                if wire_button_on_click(
                    h,
                    btn,
                    hdr,
                    h.m_hdr_on_click_menu,
                    "Header._menuButton -> OnClickMenuButton",
                ) {
                    WIRED_HEADER.store(hdr as usize, Ordering::Relaxed);
                }
            }
            set_component_go_active(h, btn, want_portrait);
            if want_portrait {
                set_selectable_interactable(h, btn, true);
            }
        }
    }

    // PartsSingleModeCommonFooter._logButton (+ wire _menuButton)
    if let (Some(off_smf), Some(off_log)) = (h.off_ui_sm_footer, h.off_smf_log_btn) {
        let smf = *((ui as *const u8).add(off_smf) as *const *mut c_void);
        if is_unity_alive(smf) {
            let log_btn = *((smf as *const u8).add(off_log) as *const *mut c_void);
            if want_portrait && WIRED_SM_FOOTER.load(Ordering::Relaxed) != smf as usize {
                let wired_log = wire_button_on_click(
                    h,
                    log_btn,
                    smf,
                    h.m_smf_on_click_log,
                    "PartsSingleModeCommonFooter._logButton -> OnClickLog",
                );
                if let Some(off_menu) = h.off_smf_menu_btn {
                    let menu_btn = *((smf as *const u8).add(off_menu) as *const *mut c_void);
                    wire_button_on_click(
                        h,
                        menu_btn,
                        smf,
                        h.m_smf_on_click_menu,
                        "PartsSingleModeCommonFooter._menuButton -> OnClickMenu",
                    );
                }
                if wired_log {
                    WIRED_SM_FOOTER.store(smf as usize, Ordering::Relaxed);
                }
            }
            set_component_go_active(h, log_btn, want_portrait);
        }
    }
}

unsafe fn enforce_portrait_buttons(ui: *mut c_void) {
    if ui.is_null() {
        return;
    }
    let Some(h) = HANDLES.get() else { return };

    // Header._menuButton
    if let (Some(off_hdr), Some(off_btn)) = (h.off_ui_header, h.off_hdr_menu_btn) {
        let hdr = *((ui as *const u8).add(off_hdr) as *const *mut c_void);
        if is_unity_alive(hdr) {
            let btn = *((hdr as *const u8).add(off_btn) as *const *mut c_void);
            if WIRED_HEADER.load(Ordering::Relaxed) != hdr as usize {
                if wire_button_on_click(
                    h,
                    btn,
                    hdr,
                    h.m_hdr_on_click_menu,
                    "Header._menuButton -> OnClickMenuButton",
                ) {
                    WIRED_HEADER.store(hdr as usize, Ordering::Relaxed);
                }
            }
            if is_unity_alive(btn) {
                if let (Some(get_go), Some(get_act)) = (h.comp_get_go_fn, h.go_active_self_fn) {
                    let go = get_go(btn, h.comp_get_go_m);
                    if is_unity_alive(go) && !get_act(go, h.go_active_self_m) {
                        if wire_button_on_click(
                            h,
                            btn,
                            hdr,
                            h.m_hdr_on_click_menu,
                            "Header._menuButton -> OnClickMenuButton (enforce)",
                        ) {
                            WIRED_HEADER.store(hdr as usize, Ordering::Relaxed);
                        }
                        if set_component_go_active(h, btn, true) {
                            set_selectable_interactable(h, btn, true);
                            log("enforce: re-enabled Header._menuButton");
                        }
                    }
                }
            }
        }
    }

    // PartsSingleModeCommonFooter._logButton (+ wire _menuButton)
    if let (Some(off_smf), Some(off_log)) = (h.off_ui_sm_footer, h.off_smf_log_btn) {
        let smf = *((ui as *const u8).add(off_smf) as *const *mut c_void);
        if is_unity_alive(smf) {
            let log_btn = *((smf as *const u8).add(off_log) as *const *mut c_void);
            if WIRED_SM_FOOTER.load(Ordering::Relaxed) != smf as usize {
                let wired_log = wire_button_on_click(
                    h,
                    log_btn,
                    smf,
                    h.m_smf_on_click_log,
                    "PartsSingleModeCommonFooter._logButton -> OnClickLog",
                );
                if let Some(off_menu) = h.off_smf_menu_btn {
                    let menu_btn = *((smf as *const u8).add(off_menu) as *const *mut c_void);
                    wire_button_on_click(
                        h,
                        menu_btn,
                        smf,
                        h.m_smf_on_click_menu,
                        "PartsSingleModeCommonFooter._menuButton -> OnClickMenu",
                    );
                }
                if wired_log {
                    WIRED_SM_FOOTER.store(smf as usize, Ordering::Relaxed);
                }
            }
            if is_unity_alive(log_btn) {
                if let (Some(get_go), Some(get_act)) = (h.comp_get_go_fn, h.go_active_self_fn) {
                    let go = get_go(log_btn, h.comp_get_go_m);
                    if is_unity_alive(go) && !get_act(go, h.go_active_self_m) {
                        if set_component_go_active(h, log_btn, true) {
                            log("enforce: re-enabled PartsSingleModeCommonFooter._logButton");
                        }
                    }
                }
            }
        }
    }
}

unsafe fn close_steam_dialog_if_alive(ui: *mut c_void) {
    if ui.is_null() {
        return;
    }
    let Some(h) = HANDLES.get() else { return };
    if let (Some(steam_off), Some(close_fn)) = (h.off_ui_steam, h.steam_close_dialog_fn) {
        let steam_ui = *((ui as *const u8).add(steam_off) as *const *mut c_void);
        if is_unity_alive(steam_ui) {
            close_fn(steam_ui, h.steam_close_dialog_m);
        }
    }
}

unsafe fn restore_steam_band_if_alive(ui: *mut c_void) {
    if ui.is_null() {
        return;
    }
    let Some(h) = HANDLES.get() else { return };
    if let (Some(steam_off), Some(restore_fn)) = (h.off_ui_steam, h.steam_restore_band_fn) {
        let steam_ui = *((ui as *const u8).add(steam_off) as *const *mut c_void);
        if is_unity_alive(steam_ui) {
            restore_fn(steam_ui, h.steam_restore_band_m);
        }
    }
}

unsafe fn log_ui_texture_and_rect(ui: *mut c_void, tag: &str) -> Option<(i32, i32)> {
    let Some(h) = HANDLES.get() else { return None };
    if ui.is_null() {
        return None;
    }

    let tex_sz = read_ui_texture_size(ui);
    let tex_info = match tex_sz {
        Some((tw, th)) => format!("{tw}x{th}"),
        None => String::from("null"),
    };

    let mut rect_info = String::from("null");
    if let (Some(cam_off), Some(get_rect)) = (h.off_ui_blit_cam, h.cam_get_rect_fn) {
        let cam = *((ui as *const u8).add(cam_off) as *const *mut c_void);
        if !cam.is_null() {
            let mut r = Rect::default();
            get_rect(cam, &mut r, h.cam_get_rect_m);
            rect_info = format!("({:.3}, {:.3}, {:.3}, {:.3})", r.x, r.y, r.w, r.h);
        }
    }

    log(&format!("{tag}: _uiTexture={tex_info} blitCam.rect={rect_info}"));
    tex_sz
}

// ============================================================================
// Hooks
// ============================================================================

unsafe extern "C" fn hk_set_blit_rect(this_ui: *mut c_void, orientation: i32, method: *const c_void) {
    seh::guard_void("hk_set_blit_rect::pre", || {
        set_last_ui_manager(this_ui);
    });
    // UnityEngine.ScreenOrientation: 0=Unknown, 1=Portrait, 2=PortraitUpsideDown, 3=LandscapeLeft, 4=LandscapeRight
    let is_vertical = orientation == 1 || orientation == 2;
    let prev_v = IS_VERTICAL.swap(is_vertical, Ordering::SeqCst);
    let enabled = PORTRAIT_ENABLED.load(Ordering::Relaxed);
    let want_portrait = enabled && is_vertical;
    log(&format!(
        "SetUiToFrameBufferBlitCameraRect(orientation={orientation} -> is_vertical={is_vertical}) prev={prev_v} portrait_enabled={enabled} -> want_portrait={want_portrait}"
    ));

    seh::guard_void("hk_set_blit_rect::state", || {
        set_prevent_reshape(want_portrait);
        if want_portrait {
            if !prev_v {
                close_steam_dialog_if_alive(this_ui);
            }
            apply_ui_state(this_ui, true);
        } else {
            apply_ui_state(this_ui, false);
        }
    });

    if let Some(d) = H_SET_BLIT_RECT.get() {
        d.call(this_ui, if want_portrait { 3 } else { orientation }, method);
    }

    seh::guard_void("hk_set_blit_rect::post", || {
        if want_portrait {
            apply_ui_state(this_ui, true);
            sync_portrait_buttons(this_ui, true);
        }
        if prev_v != is_vertical || want_portrait {
            apply_window_size(want_portrait);
        }
    });
}

unsafe extern "C" fn hk_create_rt(this_ui: *mut c_void, method: *const c_void) {
    seh::guard_void("hk_create_rt::pre", || {
        set_last_ui_manager(this_ui);
        if portrait_active() {
            if let Some(h) = HANDLES.get() {
                let (rect, uw, uh) = compute_portrait_center_rect(h);
                log(&format!(
                    "CreateRenderTextureFromScreen pre-apply: screen={uw}x{uh} CENTER_RECT=({:.1}, {:.1}, {:.1}, {:.1})",
                    rect.x, rect.y, rect.w, rect.h
                ));
            }
            apply_ui_state(this_ui, true);
        }
    });
    if let Some(d) = H_CREATE_RT.get() {
        d.call(this_ui, method);
    }
    seh::guard_void("hk_create_rt::post", || {
        let tex_sz = log_ui_texture_and_rect(this_ui, "CreateRenderTextureFromScreen");
        if portrait_active() {
            apply_ui_state(this_ui, true);
            if let Some((tw, _th)) = tex_sz {
                let prev = LAST_RT_W.swap(tw, Ordering::Relaxed);
                if prev != tw {
                    log(&format!("RT width changed {prev} -> {tw}; calling UIManager.AdjustSafeArea"));
                    call_adjust_safe_area(this_ui);
                }
            }
        } else if let Some((tw, _th)) = tex_sz {
            LAST_RT_W.store(tw, Ordering::Relaxed);
        }
    });
}

unsafe extern "C" fn hk_uidata_set_enable(this_data: *mut c_void, enable: bool, method: *const c_void) {
    let eff = if portrait_active() { false } else { enable };
    if let Some(d) = H_UIDATA_SET_ENABLE.get() {
        d.call(this_data, eff, method);
    }
}

// PURE REPLACEMENT — never calls trampoline!
unsafe extern "C" fn hk_get_touch_cam_type(pos_x: f32, _method: *const c_void) -> i32 {
    if portrait_active() {
        return 3; // CameraType.Center
    }
    let w = HANDLES
        .get()
        .map(|h| query_screen_size(h).0 as f32)
        .unwrap_or(1920.0);
    let left_w = w * (148.0 / 1920.0);
    let center_w = w * (810.0 / 1920.0);
    if pos_x <= left_w {
        1
    } else if pos_x <= left_w + center_w {
        3
    } else {
        2
    }
}

unsafe extern "C" fn hk_get_touch_offset_x(cam_type: i32, method: *const c_void) -> f32 {
    if portrait_active() {
        return 0.0;
    }
    if let Some(d) = H_GET_TOUCH_OFFSET_X.get() {
        d.call(cam_type, method)
    } else {
        0.0
    }
}

unsafe extern "C" fn hk_keep_aspect(w: f32, h: f32, method: *const c_void) {
    if portrait_active() {
        return;
    }
    if let Some(d) = H_KEEP_ASPECT.get() {
        d.call(w, h, method);
    }
}

unsafe extern "C" fn hk_set_prevent_reshape(val: bool, method: *const c_void) {
    let eff = if portrait_active() { true } else { val };
    if let Some(d) = H_SET_PREVENT_RESHAPE.get() {
        d.call(eff, method);
    }
}

unsafe extern "C" fn hk_wndproc(
    hwnd: isize,
    msg: u32,
    wparam: usize,
    lparam: isize,
    method: *const c_void,
) -> isize {
    if hwnd != 0 {
        GAME_HWND.store(hwnd, Ordering::Relaxed);
        if ALWAYS_ON_TOP.load(Ordering::Relaxed) && !TOPMOST_APPLIED.swap(true, Ordering::AcqRel) {
            PostMessageW(hwnd, WM_APP_TOPMOST, 0, 0);
        }
    }

    // Prevent F10 from activating Windows' modal system menu loop.
    if (msg == WM_SYSKEYDOWN || msg == WM_SYSKEYUP) && wparam == VK_F10 as usize {
        return 0;
    }

    if msg == WM_ACTIVATEAPP {
        APP_ACTIVE.store(wparam != 0, Ordering::Relaxed);
        FOCUS_COOLDOWN_UNTIL_MS.store(now_ms().saturating_add(350), Ordering::Relaxed);
    } else if msg == WM_ACTIVATE {
        APP_ACTIVE.store((wparam & 0xFFFF) != 0, Ordering::Relaxed);
        FOCUS_COOLDOWN_UNTIL_MS.store(now_ms().saturating_add(350), Ordering::Relaxed);
    }

    if msg == WM_APP_TICK {
        seh::guard_void("hk_wndproc::tick", || {
            if !APP_ACTIVE.load(Ordering::Relaxed) || in_focus_cooldown() {
                return;
            }
            let ui = get_last_ui_manager();
            let ui_alive = !ui.is_null() && is_unity_alive(ui);
            let ticks = REAPPLY_RT_TICKS.load(Ordering::Relaxed);
            if ticks > 0 {
                REAPPLY_RT_TICKS.store(ticks - 1, Ordering::Relaxed);
                if (ticks == 3 || ticks == 1) && ui_alive {
                    let want_portrait = portrait_active();
                    apply_ui_state(ui, want_portrait);
                    if let Some(h) = HANDLES.get() {
                        if let Some(create_rt) = h.ui_create_rt_fn {
                            create_rt(ui, h.ui_create_rt_m);
                        }
                    }
                    call_adjust_safe_area(ui);
                }
            }
            if portrait_active() && ui_alive {
                enforce_portrait_buttons(ui);
            }
            enforce_window_aspect_guard(hwnd);
        });
        return 0;
    }

    if msg == WM_APP_APPLY {
        seh::guard_void("hk_wndproc::apply", || {
            let want_portrait = portrait_active();
            log(&format!("WM_APP_APPLY: want_portrait={want_portrait}"));
            set_prevent_reshape(want_portrait);
            apply_window_size(want_portrait);
            REAPPLY_RT_TICKS.store(4, Ordering::Relaxed);
            let ui = get_last_ui_manager();
            if !ui.is_null() && is_unity_alive(ui) {
                if want_portrait {
                    close_steam_dialog_if_alive(ui);
                }
                apply_ui_state(ui, want_portrait);
                if let Some(h) = HANDLES.get() {
                    if let Some(create_rt) = h.ui_create_rt_fn {
                        create_rt(ui, h.ui_create_rt_m);
                    }
                }
                call_adjust_safe_area(ui);
                if !want_portrait && IS_VERTICAL.load(Ordering::Relaxed) {
                    restore_steam_band_if_alive(ui);
                }
            }
        });
        return 0;
    }

    if msg == WM_APP_SYNC_RES {
        SYNC_RES_PENDING.store(false, Ordering::Release);
        seh::guard_void("hk_wndproc::sync_res", || {
            sync_unity_resolution(hwnd);
        });
        return 0;
    }

    if msg == WM_APP_TOPMOST {
        seh::guard_void("hk_wndproc::topmost", || {
            apply_always_on_top(hwnd);
        });
        return 0;
    }

    if msg == WM_CLOSE {
        capture_current_window_rect(hwnd);
        save_config();
    }

    if msg == WM_SYSCOMMAND && (wparam & 0xFFF0) == SC_MAXIMIZE && is_resizable_window(hwnd) {
        toggle_aspect_maximize(hwnd);
        return 0;
    }

    if msg == WM_NCLBUTTONDBLCLK && wparam == HTCAPTION && is_resizable_window(hwnd) {
        toggle_aspect_maximize(hwnd);
        return 0;
    }

    if msg == WM_GETMINMAXINFO && lparam != 0 && is_resizable_window(hwnd) {
        let _ = if let Some(d) = H_WNDPROC.get() {
            d.call(hwnd, msg, wparam, lparam, method)
        } else {
            0
        };
        let (aspect, min_cw, min_ch) = active_aspect_and_min();
        let (lim_cw, lim_ch, dw, dh, work) = max_aspect_client_size(hwnd);
        let _ = aspect;
        let mmi = &mut *(lparam as *mut MinMaxInfo);
        mmi.pt_min_track_size = WinPoint {
            x: min_cw as i32 + dw,
            y: min_ch as i32 + dh,
        };
        mmi.pt_max_track_size = WinPoint {
            x: lim_cw + dw,
            y: lim_ch + dh,
        };
        mmi.pt_max_size = WinPoint {
            x: lim_cw + dw,
            y: lim_ch + dh,
        };
        mmi.pt_max_position = WinPoint {
            x: work.left + ((work.right - work.left) - (lim_cw + dw)) / 2,
            y: work.top,
        };
        return 0;
    }

    if msg == WM_ENTERSIZEMOVE {
        IN_SIZEMOVE.store(true, Ordering::Relaxed);
    }

    if msg == WM_SIZING && lparam != 0 && is_resizable_window(hwnd) {
        PSEUDO_MAXIMIZED.store(false, Ordering::Relaxed);
        let r = &mut *(lparam as *mut WinRect);
        let (aspect, min_cw, min_ch) = active_aspect_and_min();
        let (lim_cw, lim_ch, dw, dh, _work) = max_aspect_client_size(hwnd);
        enforce_sizing_rect(wparam, r, dw, dh, aspect, min_cw, min_ch, lim_cw, lim_ch);
        return 1;
    }

    if msg == WM_SIZE
        && wparam == 2
        && !IN_RESIZE_LOCK.load(Ordering::Relaxed)
        && !IN_SIZEMOVE.load(Ordering::Relaxed)
        && is_resizable_window(hwnd)
    {
        PostMessageW(hwnd, WM_APP_TICK, 0, 0);
    }

    if msg == WM_WINDOWPOSCHANGING
        && lparam != 0
        && !IN_RESIZE_LOCK.load(Ordering::Relaxed)
        && IsIconic(hwnd) == 0
        && IsWindowVisible(hwnd) != 0
        && is_resizable_window(hwnd)
    {
        let wp = &mut *(lparam as *mut WindowPos);
        if (wp.flags & (SWP_NOSIZE | SWP_HIDEWINDOW)) == 0 && wp.cx > 0 && wp.cy > 0 {
            let (aspect, min_cw, min_ch) = active_aspect_and_min();
            let (lim_cw, lim_ch, dw, dh, _work) = max_aspect_client_size(hwnd);
            let cw = wp.cx - dw;
            let ch = wp.cy - dh;
            if cw > 0 && ch > 0 {
                if (((cw as f32) / (ch as f32)) - aspect).abs() > 0.005
                    || cw > lim_cw
                    || ch > lim_ch
                {
                    let (ncw, nch) =
                        fit_aspect_inside(cw.min(lim_cw), ch.min(lim_ch), aspect, min_cw, min_ch);
                    wp.cx = ncw + dw;
                    wp.cy = nch + dh;
                    PSEUDO_MAXIMIZED.store(false, Ordering::Relaxed);
                    if !SYNC_RES_PENDING.swap(true, Ordering::AcqRel) {
                        PostMessageW(hwnd, WM_APP_SYNC_RES, 0, 0);
                    }
                }
            }
        }
    }

    if msg == WM_EXITSIZEMOVE && is_resizable_window(hwnd) {
        IN_SIZEMOVE.store(false, Ordering::Relaxed);
        if !SYNC_RES_PENDING.swap(true, Ordering::AcqRel) {
            PostMessageW(hwnd, WM_APP_SYNC_RES, 0, 0);
        }
        capture_current_window_rect(hwnd);
        save_config();
    }

    if let Some(d) = H_WNDPROC.get() {
        d.call(hwnd, msg, wparam, lparam, method)
    } else {
        0
    }
}

unsafe extern "C" fn hk_push_steam_dialog(
    this_mgr: *mut c_void,
    dialog_data: *mut c_void,
    method: *const c_void,
) -> bool {
    log(&format!(
        "DialogManager.PushSteamDialogSequence called (portrait_active={})",
        portrait_active()
    ));
    if let Some(d) = H_PUSH_STEAM_DIALOG.get() {
        d.call(this_mgr, dialog_data, method)
    } else {
        false
    }
}

unsafe extern "C" fn hk_adjust_split_touch(pos: *mut Vec2, method: *const c_void) -> i32 {
    if portrait_active() && !pos.is_null() {
        if let Some(h) = HANDLES.get() {
            let (uw, uh) = query_screen_size(h);
            if uw > 0 && uh > 0 {
                let p = &mut *pos;
                let rt_w = portrait_rt_width();
                p.x *= rt_w / (uw as f32);
                p.y *= 1920.0 / (uh as f32);
                return 3; // CameraType.Center
            }
        }
    }
    if let Some(d) = H_ADJUST_SPLIT_TOUCH.get() {
        d.call(pos, method)
    } else {
        3
    }
}

unsafe extern "C" fn hk_gallop_mouse_pos(out: *mut Vec3, method: *const c_void) -> *mut Vec3 {
    let ret = if let Some(d) = H_GALLOP_MOUSE_POS.get() {
        d.call(out, method)
    } else {
        out
    };
    if portrait_active() && !out.is_null() {
        if let Some(h) = HANDLES.get() {
            let (uw, uh) = query_screen_size(h);
            if uw > 0 && uh > 0 {
                let rt_w = portrait_rt_width();
                (*out).x *= (rt_w / 1920.0) * (uh as f32) / (uw as f32);
            }
        }
    }
    ret
}

// PURE REPLACEMENT — never calls trampoline!
unsafe extern "C" fn hk_screen_get_width(_method: *const c_void) -> i32 {
    if !read_screen_is_vertical() {
        1920
    } else if PORTRAIT_ENABLED.load(Ordering::Relaxed) && USE_9_16.load(Ordering::Relaxed) {
        1080
    } else {
        1440
    }
}

unsafe extern "C" fn hk_tap_adjust_touch(this_tap: *mut c_void, pos: *mut Vec3, method: *const c_void) {
    if portrait_active() && !this_tap.is_null() && !pos.is_null() {
        if let Some(h) = HANDLES.get() {
            if let (
                Some(get_raw),
                Some(get_pw),
                Some(get_ph),
                Some(s2w),
                Some(tf_inv),
                Some(off_cam),
                Some(off_tf),
            ) = (
                h.input_mouse_pos_fn,
                h.cam_pixel_w_fn,
                h.cam_pixel_h_fn,
                h.cam_s2w_fn,
                h.tf_inv_fn,
                h.off_tap_cam,
                h.off_tap_cam_tf,
            ) {
                let cam = *((this_tap as *const u8).add(off_cam) as *const *mut c_void);
                let cam_tf = *((this_tap as *const u8).add(off_tf) as *const *mut c_void);
                if !cam.is_null() && !cam_tf.is_null() {
                    let mut raw = Vec3::default();
                    get_raw(&mut raw, h.input_mouse_pos_m);
                    let (uw, uh) = query_screen_size(h);
                    let pw = get_pw(cam, h.cam_pixel_w_m);
                    let ph = get_ph(cam, h.cam_pixel_h_m);
                    if uw > 0 && uh > 0 && pw > 0 && ph > 0 {
                        let cam_pos = Vec3 {
                            x: raw.x * (pw as f32) / (uw as f32),
                            y: raw.y * (ph as f32) / (uh as f32),
                            z: 0.0,
                        };
                        let mut world = Vec3::default();
                        s2w(cam, &cam_pos, 2, &mut world, h.cam_s2w_m);
                        let mut local = Vec3::default();
                        tf_inv(cam_tf, &world, &mut local, h.tf_inv_m);
                        local.z = -10.0;
                        *pos = local;
                        return;
                    }
                }
            }
        }
    }
    if let Some(d) = H_TAP_ADJUST_TOUCH.get() {
        d.call(this_tap, pos, method);
    }
}

unsafe extern "C" fn hk_header_init(this_hdr: *mut c_void, method: *const c_void) {
    WIRED_HEADER.store(0, Ordering::Relaxed);
    if let Some(d) = H_HEADER_INIT.get() {
        d.call(this_hdr, method);
    }
    if portrait_active() && is_unity_alive(this_hdr) {
        if let Some(h) = HANDLES.get() {
            if let Some(off_btn) = h.off_hdr_menu_btn {
                let btn = *((this_hdr as *const u8).add(off_btn) as *const *mut c_void);
                if wire_button_on_click(
                    h,
                    btn,
                    this_hdr,
                    h.m_hdr_on_click_menu,
                    "Header._menuButton -> OnClickMenuButton",
                ) {
                    WIRED_HEADER.store(this_hdr as usize, Ordering::Relaxed);
                }
                if set_component_go_active(h, btn, true) {
                    set_selectable_interactable(h, btn, true);
                    log("Header.Initialize: enabled _menuButton");
                }
            }
        }
    }
}

unsafe extern "C" fn hk_header_show(this_hdr: *mut c_void, arg1: *mut c_void, method: *const c_void) {
    if let Some(d) = H_HEADER_SHOW.get() {
        d.call(this_hdr, arg1, method);
    }
    if portrait_active() && is_unity_alive(this_hdr) {
        if let Some(h) = HANDLES.get() {
            if let Some(off_btn) = h.off_hdr_menu_btn {
                let btn = *((this_hdr as *const u8).add(off_btn) as *const *mut c_void);
                if wire_button_on_click(
                    h,
                    btn,
                    this_hdr,
                    h.m_hdr_on_click_menu,
                    "Header._menuButton -> OnClickMenuButton (Show)",
                ) {
                    WIRED_HEADER.store(this_hdr as usize, Ordering::Relaxed);
                }
                set_component_go_active(h, btn, true);
                set_selectable_interactable(h, btn, true);
            }
        }
    }
}

unsafe extern "C" fn hk_header_on_click_menu(this_hdr: *mut c_void, method: *const c_void) {
    let mut dhm_is_open = false;
    let mut dm_show = false;
    if let Some(h) = HANDLES.get() {
        if let Some(f) = h.dhm_is_open_fn {
            dhm_is_open = f(h.dhm_is_open_m);
        }
        if let Some(f) = h.dm_is_show_dialog_fn {
            dm_show = f(h.dm_is_show_dialog_m);
        }
        log(&format!(
            "Header.OnClickMenuButton clicked (portrait_active={}, dhm_is_open={dhm_is_open}, dm_show={dm_show})",
            portrait_active()
        ));
        if portrait_active() && dhm_is_open && !dm_show {
            if let Some(clear) = h.dhm_clear_ref_fn {
                clear(h.dhm_clear_ref_m);
                log("Header.OnClickMenuButton: cleared stale DialogHomeMenuMain reference");
            }
        }
    } else {
        log(&format!(
            "Header.OnClickMenuButton clicked (portrait_active={})",
            portrait_active()
        ));
    }
    if let Some(d) = H_HEADER_ON_CLICK_MENU.get() {
        d.call(this_hdr, method);
    }
}

unsafe extern "C" fn hk_smf_setup(this_smf: *mut c_void, method: *const c_void) {
    if let Some(d) = H_SMF_SETUP.get() {
        d.call(this_smf, method);
    }
    if portrait_active() && is_unity_alive(this_smf) {
        if let Some(h) = HANDLES.get() {
            if let Some(off_log) = h.off_smf_log_btn {
                let log_btn = *((this_smf as *const u8).add(off_log) as *const *mut c_void);
                if WIRED_SM_FOOTER.load(Ordering::Relaxed) != this_smf as usize {
                    let wired_log = wire_button_on_click(
                        h,
                        log_btn,
                        this_smf,
                        h.m_smf_on_click_log,
                        "PartsSingleModeCommonFooter._logButton -> OnClickLog",
                    );
                    if let Some(off_menu) = h.off_smf_menu_btn {
                        let menu_btn = *((this_smf as *const u8).add(off_menu) as *const *mut c_void);
                        wire_button_on_click(
                            h,
                            menu_btn,
                            this_smf,
                            h.m_smf_on_click_menu,
                            "PartsSingleModeCommonFooter._menuButton -> OnClickMenu",
                        );
                    }
                    if wired_log {
                        WIRED_SM_FOOTER.store(this_smf as usize, Ordering::Relaxed);
                    }
                }
                set_component_go_active(h, log_btn, true);
                set_selectable_interactable(h, log_btn, true);
                if !LOGGED_SMF_SETUP.swap(true, Ordering::Relaxed) {
                    let menu_str = if let Some(off_menu) = h.off_smf_menu_btn {
                        let menu_btn = *((this_smf as *const u8).add(off_menu) as *const *mut c_void);
                        get_component_active_self(h, menu_btn)
                    } else {
                        "no_off".to_string()
                    };
                    let log_str = get_component_active_self(h, log_btn);
                    log(&format!(
                        "PartsSingleModeCommonFooter.Setup: _logButton.activeSelf={log_str} _menuButton.activeSelf={menu_str}"
                    ));
                }
            }
        }
    }
}

unsafe extern "C" fn hk_smf_set_btn_enable(
    this_smf: *mut c_void,
    skip: bool,
    shortcut: bool,
    menu: bool,
    log_en: bool,
    method: *const c_void,
) {
    if let Some(d) = H_SMF_SET_BTN_ENABLE.get() {
        d.call(this_smf, skip, shortcut, menu, log_en, method);
    }
    if portrait_active() && is_unity_alive(this_smf) {
        if let Some(h) = HANDLES.get() {
            if let Some(off_log) = h.off_smf_log_btn {
                let log_btn = *((this_smf as *const u8).add(off_log) as *const *mut c_void);
                set_selectable_interactable(h, log_btn, log_en);
            }
        }
    }
}

unsafe extern "C" fn hk_home_menu_open(
    on_close: *mut c_void,
    on_intercept: *mut c_void,
    stack_type: i32,
    form_type: i32,
    method: *const c_void,
) {
    if portrait_active() && stack_type == 1000 {
        log("DialogHomeMenuMain.Open(stackType=1000) suppressed in portrait mode");
        return;
    }
    let eff_form = if portrait_active() && form_type == 12 {
        9 // FormType.BIG_ONE_BUTTON (green header bar + Close button)
    } else {
        form_type
    };
    log(&format!(
        "DialogHomeMenuMain.Open(stackType={stack_type}, formType={form_type} -> {eff_form})"
    ));
    if let Some(d) = H_HOME_MENU_OPEN.get() {
        d.call(on_close, on_intercept, stack_type, eff_form, method);
    }
}

unsafe extern "C" fn hk_smf_on_click_log(this_smf: *mut c_void, method: *const c_void) {
    log(&format!(
        "PartsSingleModeCommonFooter.OnClickLog clicked (portrait_active={})",
        portrait_active()
    ));
    if let Some(d) = H_SMF_ON_CLICK_LOG.get() {
        d.call(this_smf, method);
    }
}

unsafe extern "C" fn hk_smf_on_click_menu(this_smf: *mut c_void, method: *const c_void) {
    log(&format!(
        "PartsSingleModeCommonFooter.OnClickMenu clicked (portrait_active={})",
        portrait_active()
    ));
    if let Some(d) = H_SMF_ON_CLICK_MENU.get() {
        d.call(this_smf, method);
    }
}

unsafe extern "C" fn hk_sm_log_push(
    on_destroy: *mut c_void,
    stack_type: i32,
    form_type: i32,
    method: *const c_void,
) -> *mut c_void {
    if portrait_active() && stack_type == 1000 {
        log("SingleModeLogDialog.PushDialog(stackType=1000) suppressed in portrait mode");
        return std::ptr::null_mut();
    }
    let eff_form = if portrait_active() && stack_type != 1000 && form_type == 12 {
        9 // FormType.BIG_ONE_BUTTON (green header bar + Close button)
    } else {
        form_type
    };
    log(&format!(
        "SingleModeLogDialog.PushDialog(stackType={stack_type}, formType={form_type} -> {eff_form}, portrait_active={})",
        portrait_active()
    ));
    if let Some(d) = H_SM_LOG_PUSH.get() {
        d.call(on_destroy, stack_type, eff_form, method)
    } else {
        std::ptr::null_mut()
    }
}

unsafe extern "C" fn hk_topmenu_setup_pos(this_tm: *mut c_void, method: *const c_void) {
    if portrait_active() {
        log("DialogSingleModeTopMenu.SetupButtonPositions skipped in portrait (Career Profile kept)");
        return;
    }
    if let Some(d) = H_TOPMENU_SETUP_POS.get() {
        d.call(this_tm, method);
    }
}

// PURE REPLACEMENT — never calls trampoline! (prologue is sub rsp, 0x28; cmp [rip+...], 0)
unsafe extern "C" fn hk_reserve_open_right_dialog(_method: *const c_void) {
    if portrait_active() {
        log("DialogManager.ReserveOpenRightDialog suppressed in portrait mode");
        return;
    }
    if let Some(h) = HANDLES.get() {
        if let Some(set_static) = h.field_static_set_value {
            if !h.f_open_right_reserved.is_null() {
                let mut v: bool = true;
                set_static(h.f_open_right_reserved, &mut v as *mut bool as *mut c_void);
            }
        }
    }
}

unsafe extern "C" fn hk_instantiate_dialog(data: *mut c_void, method: *const c_void) -> *mut c_void {
    if portrait_active() && !data.is_null() {
        let stack = *((data as *const u8).add(0x68) as *const i32);
        let canvas = *((data as *const u8).add(0x30) as *const i32);
        if stack == 0x3e9 || canvas == 0x3e9 {
            *((data as *mut u8).add(0x68) as *mut i32) = 1; // DispStackType.Simple
            *((data as *mut u8).add(0x30) as *mut i32) = 0; // UIManager.DialogCanvas
            *((data as *mut u8).add(0xe8) as *mut *mut c_void) = std::ptr::null_mut();
            *((data as *mut u8).add(0x130) as *mut u8) = 0;
            log(&format!(
                "DialogManager.InstantiateDialog: redirected SteamRight (stack=0x{stack:x}, canvas=0x{canvas:x}) -> center DialogCanvas"
            ));
        }
    }
    if let Some(d) = H_INSTANTIATE_DIALOG.get() {
        d.call(data, method)
    } else {
        std::ptr::null_mut()
    }
}

unsafe extern "C" fn hk_title_ori_movenext(this_enum: *mut c_void, method: *const c_void) -> bool {
    if PORTRAIT_ENABLED.load(Ordering::Relaxed) && !this_enum.is_null() {
        if let Some(h) = HANDLES.get() {
            if let Some(set_ori) = h.ori_wrapper_set_fn {
                let state = *((this_enum as *const u8).add(0x10) as *const i32);
                if state == 0 {
                    *((this_enum as *mut u8).add(0x10) as *mut i32) = -1;
                    let wrapper = *((this_enum as *const u8).add(0x20) as *const *mut c_void);
                    if !wrapper.is_null() {
                        set_ori(wrapper, 1, h.ori_wrapper_set_m); // ScreenOrientation.Portrait
                        log("TitleViewController.GetChangeViewOrientation: forced Portrait (1)");
                    }
                }
                return false;
            }
        }
    }
    if let Some(d) = H_TITLE_ORI_MOVENEXT.get() {
        d.call(this_enum, method)
    } else {
        false
    }
}

unsafe fn read_comp_rect(h: &RuntimeHandles, comp: *mut c_void) -> Option<UiElemRect> {
    if !is_unity_alive(comp) {
        return None;
    }
    let get_tf = h.comp_get_tf_fn?;
    let get_anc = h.rt_get_anchored_fn?;
    let get_sd = h.rt_get_size_delta_fn?;
    let tf = get_tf(comp, h.comp_get_tf_m);
    if !is_unity_alive(tf) {
        return None;
    }
    let mut anchored = Vec2::default();
    let mut size_delta = Vec2::default();
    get_anc(tf, &mut anchored, h.rt_get_anchored_m);
    get_sd(tf, &mut size_delta, h.rt_get_size_delta_m);
    Some(UiElemRect {
        anchored,
        size_delta,
    })
}

unsafe fn write_comp_rect(h: &RuntimeHandles, comp: *mut c_void, r: UiElemRect) {
    if !is_unity_alive(comp) {
        return;
    }
    let (Some(get_tf), Some(set_anc), Some(set_sd)) =
        (h.comp_get_tf_fn, h.rt_set_anchored_fn, h.rt_set_size_delta_fn)
    else {
        return;
    };
    let tf = get_tf(comp, h.comp_get_tf_m);
    if !is_unity_alive(tf) {
        return;
    }
    set_anc(tf, &r.anchored, h.rt_set_anchored_m);
    set_sd(tf, &r.size_delta, h.rt_set_size_delta_m);
}

unsafe fn read_field_ptr(obj: *mut c_void, off: Option<usize>) -> *mut c_void {
    match off {
        Some(o) if !obj.is_null() => *((obj as *const u8).add(o) as *const *mut c_void),
        _ => std::ptr::null_mut(),
    }
}

unsafe fn snapshot_cc_layout(h: &RuntimeHandles, cc: *mut c_void) -> CircleChatLayout {
    CircleChatLayout {
        stamp: read_comp_rect(h, read_field_ptr(cc, h.off_cc_stamp_btn)),
        item_req: read_comp_rect(h, read_field_ptr(cc, h.off_cc_item_req_btn)),
        share: read_comp_rect(h, read_field_ptr(cc, h.off_cc_share_btn)),
        input: read_comp_rect(h, read_field_ptr(cc, h.off_cc_input)),
    }
}

unsafe fn restore_cc_layout(h: &RuntimeHandles, cc: *mut c_void, layout: CircleChatLayout) {
    if let Some(r) = layout.stamp {
        write_comp_rect(h, read_field_ptr(cc, h.off_cc_stamp_btn), r);
    }
    if let Some(r) = layout.item_req {
        write_comp_rect(h, read_field_ptr(cc, h.off_cc_item_req_btn), r);
    }
    if let Some(r) = layout.share {
        write_comp_rect(h, read_field_ptr(cc, h.off_cc_share_btn), r);
    }
    if let Some(r) = layout.input {
        write_comp_rect(h, read_field_ptr(cc, h.off_cc_input), r);
    }
}

unsafe fn ensure_cc_item_request_button(h: &RuntimeHandles, cc: *mut c_void, tag: &str) {
    let btn = read_field_ptr(cc, h.off_cc_item_req_btn);
    if !is_unity_alive(btn) {
        return;
    }
    if WIRED_CIRCLE_CHAT.load(Ordering::Relaxed) != cc as usize {
        let label = format!("CircleChat._itemRequestButton -> OnClickItemRequest ({tag})");
        if wire_button_on_click(h, btn, cc, h.m_cc_on_click_item_req, &label) {
            WIRED_CIRCLE_CHAT.store(cc as usize, Ordering::Relaxed);
        }
    }
    set_component_go_active(h, btn, true);
    set_selectable_interactable(h, btn, true);
}

unsafe extern "C" fn hk_cc_init(this_cc: *mut c_void, method: *const c_void) {
    WIRED_CIRCLE_CHAT.store(0, Ordering::Relaxed);
    LOGGED_CC_UPDATE_ITEM_REQ.store(false, Ordering::Relaxed);

    let pre = if is_unity_alive(this_cc) {
        HANDLES.get().map(|h| {
            let layout = snapshot_cc_layout(h, this_cc);
            let slot = CC_ORIG_LAYOUT.get_or_init(|| Mutex::new(None));
            if let Ok(mut g) = slot.lock() {
                *g = Some((this_cc as usize, layout));
            }
            layout
        })
    } else {
        None
    };

    if let Some(d) = H_CC_INIT.get() {
        d.call(this_cc, method);
    }

    if portrait_active() && is_unity_alive(this_cc) {
        if let Some(h) = HANDLES.get() {
            let post = snapshot_cc_layout(h, this_cc);
            let btn = read_field_ptr(this_cc, h.off_cc_item_req_btn);
            let act_str = get_component_active_self(h, btn);
            log(&format!(
                "CircleChat.Initialize: itemReq.activeSelf={act_str} pre={pre:?} post={post:?}"
            ));
            if let Some(orig) = pre {
                restore_cc_layout(h, this_cc, orig);
            }
            ensure_cc_item_request_button(h, this_cc, "Initialize");
        }
    }
}

unsafe extern "C" fn hk_cc_setting_partner(this_cc: *mut c_void, method: *const c_void) {
    if let Some(d) = H_CC_SETTING_PARTNER.get() {
        d.call(this_cc, method);
    }
    if portrait_active() && is_unity_alive(this_cc) {
        if let Some(h) = HANDLES.get() {
            let saved = CC_ORIG_LAYOUT
                .get()
                .and_then(|m| m.lock().ok())
                .and_then(|g| *g);
            if let Some((ptr, layout)) = saved {
                if ptr == this_cc as usize {
                    restore_cc_layout(h, this_cc, layout);
                }
            }
            ensure_cc_item_request_button(h, this_cc, "SettingPartnerShareButton");
        }
    }
}

unsafe extern "C" fn hk_cc_update_item_req(this_cc: *mut c_void, method: *const c_void) {
    if let Some(d) = H_CC_UPDATE_ITEM_REQ.get() {
        d.call(this_cc, method);
    }
    if portrait_active() && is_unity_alive(this_cc) {
        if let Some(h) = HANDLES.get() {
            ensure_cc_item_request_button(h, this_cc, "UpdateItemRequestStatus");
            if !LOGGED_CC_UPDATE_ITEM_REQ.swap(true, Ordering::Relaxed) {
                let btn = read_field_ptr(this_cc, h.off_cc_item_req_btn);
                let badge = read_field_ptr(this_cc, h.off_cc_item_req_badge);
                log(&format!(
                    "CircleChat.UpdateItemRequestStatus: itemReq.activeSelf={} badge.activeSelf={}",
                    get_component_active_self(h, btn),
                    get_component_active_self(h, badge),
                ));
            }
        }
    }
}

unsafe extern "C" fn hk_cc_on_click_item_req(this_cc: *mut c_void, method: *const c_void) {
    let is_toggle = HANDLES
        .get()
        .and_then(|h| h.off_cc_is_toggle)
        .filter(|_| !this_cc.is_null())
        .map(|o| *((this_cc as *const u8).add(o) as *const u8) != 0);
    log(&format!(
        "CircleChat.OnClickItemRequest clicked (portrait_active={}, is_toggle={is_toggle:?})",
        portrait_active()
    ));
    if let Some(d) = H_CC_ON_CLICK_ITEM_REQ.get() {
        d.call(this_cc, method);
    }
}

unsafe extern "C" fn hk_dcir_form_type(this_dlg: *mut c_void, method: *const c_void) -> i32 {
    let raw = H_DCIR_FORM_TYPE
        .get()
        .map(|d| d.call(this_dlg, method))
        .unwrap_or(9);
    let eff = if portrait_active() && raw == 12 { 9 } else { raw };
    if raw != eff {
        log(&format!(
            "DialogCircleItemRequest.GetFormType() -> {raw} (eff={eff}, portrait_active={})",
            portrait_active()
        ));
    }
    eff
}

unsafe extern "C" fn hk_dcirt_form_type(this_dlg: *mut c_void, method: *const c_void) -> i32 {
    let raw = H_DCIRT_FORM_TYPE
        .get()
        .map(|d| d.call(this_dlg, method))
        .unwrap_or(9);
    let eff = if portrait_active() && raw == 12 { 9 } else { raw };
    if raw != eff {
        log(&format!(
            "DialogCircleItemRequestToggle.GetFormType() -> {raw} (eff={eff}, portrait_active={})",
            portrait_active()
        ));
    }
    eff
}

unsafe extern "C" fn hk_dcird_form_type(this_dlg: *mut c_void, method: *const c_void) -> i32 {
    let raw = H_DCIRD_FORM_TYPE
        .get()
        .map(|d| d.call(this_dlg, method))
        .unwrap_or(9);
    let eff = if portrait_active() && raw == 12 { 9 } else { raw };
    if raw != eff {
        log(&format!(
            "DialogCircleItemRequestDetail.GetFormType() -> {raw} (eff={eff}, portrait_active={})",
            portrait_active()
        ));
    }
    eff
}

unsafe fn install_detour<T: retour::Function>(
    name: &str,
    target: *const c_void,
    detour: T,
    slot: &OnceLock<GenericDetour<T>>,
) {
    if target.is_null() {
        log(&format!("HOOK {name}: SKIP (null target)"));
        return;
    }
    let target_fn: T = std::mem::transmute_copy(&target);
    match GenericDetour::new(target_fn, detour) {
        Ok(d) => match d.enable() {
            Ok(()) => {
                let _ = slot.set(d);
                log(&format!("HOOK {name}: ok @ {:p}", target));
            }
            Err(e) => log(&format!("HOOK {name}: enable failed: {e:?}")),
        },
        Err(e) => log(&format!("HOOK {name}: create failed: {e:?}")),
    }
}

fn hotkey_loop() {
    let mut prev_f9 = false;
    let mut prev_f10 = false;
    let mut prev_f11 = false;
    let mut tick_count: u32 = 0;
    loop {
        std::thread::sleep(Duration::from_millis(80));
        let mut hwnd = GAME_HWND.load(Ordering::Relaxed);
        if hwnd == 0 {
            let found = find_unity_window();
            if found != 0 {
                GAME_HWND.store(found, Ordering::Relaxed);
                hwnd = found;
                log(&format!("hotkey_loop captured UnityWndClass hwnd={hwnd:#x}"));
                if ALWAYS_ON_TOP.load(Ordering::Relaxed)
                    && !TOPMOST_APPLIED.swap(true, Ordering::AcqRel)
                {
                    unsafe { PostMessageW(hwnd, WM_APP_TOPMOST, 0, 0) };
                }
            } else {
                continue;
            }
        }
        tick_count = tick_count.wrapping_add(1);
        if tick_count % 3 == 0 && APP_ACTIVE.load(Ordering::Relaxed) && !in_focus_cooldown() {
            unsafe { PostMessageW(hwnd, WM_APP_TICK, 0, 0) };
        }
        if tick_count % 4 == 0 {
            seh::guard_void("hotkey_loop::poll_cfg", || {
                poll_external_config(hwnd);
            });
        }
        let fg = unsafe { GetForegroundWindow() };
        if fg != hwnd {
            prev_f9 = false;
            prev_f10 = false;
            prev_f11 = false;
            continue;
        }
        let f9 = unsafe { (GetAsyncKeyState(VK_F9) as u16) & 0x8000 != 0 };
        let f10 = unsafe { (GetAsyncKeyState(VK_F10) as u16) & 0x8000 != 0 };
        let f11 = unsafe { (GetAsyncKeyState(VK_F11) as u16) & 0x8000 != 0 };

        if f9 && !prev_f9 {
            let new_val = !PORTRAIT_ENABLED.load(Ordering::Relaxed);
            PORTRAIT_ENABLED.store(new_val, Ordering::SeqCst);
            log(&format!("HOTKEY F9: PORTRAIT_ENABLED = {new_val}"));
            save_config();
            unsafe { PostMessageW(hwnd, WM_APP_APPLY, 0, 0) };
        }
        if f10 && !prev_f10 {
            let new_val = !USE_9_16.load(Ordering::Relaxed);
            USE_9_16.store(new_val, Ordering::SeqCst);
            log(&format!(
                "HOTKEY F10: aspect = {}",
                if new_val { "9:16" } else { "3:4" }
            ));
            save_config();
            if portrait_active() {
                unsafe { PostMessageW(hwnd, WM_APP_APPLY, 0, 0) };
            }
        }
        if f11 && !prev_f11 {
            let new_val = !ALWAYS_ON_TOP.load(Ordering::Relaxed);
            ALWAYS_ON_TOP.store(new_val, Ordering::SeqCst);
            log(&format!("HOTKEY F11: ALWAYS_ON_TOP = {new_val}"));
            save_config();
            unsafe { PostMessageW(hwnd, WM_APP_TOPMOST, 0, 0) };
        }
        prev_f9 = f9;
        prev_f10 = f10;
        prev_f11 = f11;
    }
}

fn find_unity_window() -> isize {
    let cls: Vec<u16> = "UnityWndClass\0".encode_utf16().collect();
    let me = unsafe { GetCurrentProcessId() };
    let mut hwnd: isize = 0;
    loop {
        hwnd = unsafe { FindWindowExW(0, hwnd, cls.as_ptr(), std::ptr::null()) };
        if hwnd == 0 {
            return 0;
        }
        let mut pid: u32 = 0;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if pid == me {
            return hwnd;
        }
    }
}

fn wait_for_unity_window(timeout_ms: u64) -> bool {
    let mut waited = 0u64;
    loop {
        let hwnd = find_unity_window();
        if hwnd != 0 {
            GAME_HWND.store(hwnd, Ordering::Relaxed);
            log(&format!("UnityWndClass ready ({waited}ms, hwnd={hwnd:#x})"));
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
        waited += 100;
        if waited >= timeout_ms {
            return false;
        }
    }
}

fn boot() {
    init_log();
    load_config();

    let mut waited = 0u64;
    let ga = loop {
        let h = unsafe { GetModuleHandleA(b"GameAssembly.dll\0".as_ptr() as *const c_char) };
        if !h.is_null() {
            break h;
        }
        std::thread::sleep(Duration::from_millis(100));
        waited += 100;
        if waited >= 60_000 {
            log("ERROR: timed out waiting for GameAssembly.dll");
            return;
        }
    };
    log(&format!("GameAssembly.dll base = {:p}", ga));

    // Wait for Unity's window before touching IL2CPP so il2cpp_init() + GC_allow_register_threads()
    // have already run.
    if !wait_for_unity_window(60_000) {
        log("ERROR: timed out waiting for UnityWndClass");
        return;
    }
    std::thread::sleep(Duration::from_millis(1500));

    let api = match unsafe { Api::load(ga) } {
        Ok(a) => a,
        Err(e) => {
            log(&format!("ERROR: Api::load failed: {e}"));
            return;
        }
    };

    let mut dwait = 0u64;
    let dom = loop {
        let d = seh::guard("uma_portrait::domain_get", std::ptr::null_mut(), || unsafe {
            (api.domain_get)()
        });
        if !d.is_null() {
            break d;
        }
        std::thread::sleep(Duration::from_millis(100));
        dwait += 100;
        if dwait >= 60_000 {
            log("ERROR: timed out waiting for il2cpp_domain_get()");
            return;
        }
    };

    let thread = unsafe { (api.thread_attach)(dom) };
    if thread.is_null() {
        log("ERROR: il2cpp_thread_attach returned null");
        return;
    }
    let mut cwait = 0u64;
    let k_ui = loop {
        let k = seh::guard("uma_portrait::find_class", std::ptr::null_mut(), || unsafe {
            api.find_class(dom, "Gallop", "UIManager")
        });
        if !k.is_null() {
            break k;
        }
        std::thread::sleep(Duration::from_millis(100));
        cwait += 100;
        if cwait >= 60_000 {
            log("ERROR: timed out waiting for Gallop.UIManager");
            unsafe { (api.thread_detach)(thread) };
            return;
        }
    };
    std::thread::sleep(Duration::from_millis(500));

    seh::guard_void("uma_portrait::install", || unsafe {
        let k_steam = api.find_class(dom, "Gallop", "SteamUIManager");
        let k_uidata = api.find_nested_class(k_steam, "UIData");
        let k_resize = api.find_class(dom, "Gallop", "StandaloneWindowResize");
        let k_screen = api.find_class(dom, "Gallop", "Screen");
        if let Some(cinit) = api.runtime_class_init {
            if !k_screen.is_null() {
                cinit(k_screen);
            }
        }
        let f_screen_is_vertical = if !k_screen.is_null() {
            CString::new("<IsVertical>k__BackingField")
                .map(|c| (api.class_get_field_from_name)(k_screen, c.as_ptr()))
                .unwrap_or(std::ptr::null_mut())
        } else {
            std::ptr::null_mut()
        };
        let k_dlg_mgr = api.find_class(dom, "Gallop", "DialogManager");
        if let Some(cinit) = api.runtime_class_init {
            if !k_dlg_mgr.is_null() {
                cinit(k_dlg_mgr);
            }
        }
        let f_open_right_reserved = if !k_dlg_mgr.is_null() {
            CString::new("_openRightDialogReserved")
                .map(|c| (api.class_get_field_from_name)(k_dlg_mgr, c.as_ptr()))
                .unwrap_or(std::ptr::null_mut())
        } else {
            std::ptr::null_mut()
        };
        let k_uscreen = api.find_class(dom, "UnityEngine", "Screen");
        let k_cam = api.find_class(dom, "UnityEngine", "Camera");
        let k_beh = api.find_class(dom, "UnityEngine", "Behaviour");
        let k_tex = api.find_class(dom, "UnityEngine", "Texture");
        let k_tap = api.find_class(dom, "Gallop", "TapEffectController");
        let k_input = api.find_class(dom, "UnityEngine", "Input");
        let k_tf = api.find_class(dom, "UnityEngine", "Transform");
        let k_comp = api.find_class(dom, "UnityEngine", "Component");
        let k_go = api.find_class(dom, "UnityEngine", "GameObject");
        let k_sel = api.find_class(dom, "UnityEngine.UI", "Selectable");
        let k_hdr = api.find_class(dom, "Gallop", "Header");
        let k_smf = api.find_class(dom, "Gallop", "PartsSingleModeCommonFooter");
        let k_dhm = api.find_class(dom, "Gallop", "DialogHomeMenuMain");
        let k_sm_log = api.find_class(dom, "Gallop", "SingleModeLogDialog");
        let k_btn = api.find_class(dom, "Gallop", "ButtonCommon");
        let k_rt = api.find_class(dom, "UnityEngine", "RectTransform");
        let k_cc = api.find_class(dom, "Gallop", "CircleChat");
        let k_dcir = api.find_class(dom, "Gallop", "DialogCircleItemRequest");
        let k_dcirt = api.find_class(dom, "Gallop", "DialogCircleItemRequestToggle");
        let k_dcird = api.find_class(dom, "Gallop", "DialogCircleItemRequestDetail");

        let m_input_mp = api.method(k_input, "get_mousePosition_Injected", 1);
        let m_cam_pw = api.method(k_cam, "get_pixelWidth", 0);
        let m_cam_ph = api.method(k_cam, "get_pixelHeight", 0);
        let m_cam_s2w = api.method(k_cam, "ScreenToWorldPoint_Injected", 3);
        let m_tf_inv = api.method(k_tf, "InverseTransformPoint_Injected", 2);
        let m_comp_go = api.method(k_comp, "get_gameObject", 0);
        let m_comp_tf = api.method(k_comp, "get_transform", 0);
        let m_rt_get_anc = api.method(k_rt, "get_anchoredPosition_Injected", 1);
        let m_rt_set_anc = api.method(k_rt, "set_anchoredPosition_Injected", 1);
        let m_rt_get_sd = api.method(k_rt, "get_sizeDelta_Injected", 1);
        let m_rt_set_sd = api.method(k_rt, "set_sizeDelta_Injected", 1);
        let m_cc_on_click_item_req = api.method(k_cc, "OnClickItemRequest", 0);
        let m_go_act = api.method(k_go, "get_activeSelf", 0);
        let m_go_set_act = api.method(k_go, "SetActive", 1);
        let m_sel_set_int = api.method(k_sel, "set_interactable", 1);
        let m_steam_close_dlg = api.method(k_steam, "CloseDialog", 0);
        let m_steam_restore_band = api.method(k_steam, "RestorePrevSelectedBandMenu", 0);
        let k_ori_wrap = api.find_nested_class(k_screen, "ScreenOrientationClassWrapper");
        let m_ori_wrap_set = api.method(k_ori_wrap, "set_Orientation", 1);
        let m_btn_set_on_click = api.method(k_btn, "SetOnClick", 1);
        let k_btn_callback = match (api.method_get_param, api.class_from_type) {
            (Some(get_param), Some(cls_from_t)) if !m_btn_set_on_click.is_null() => {
                let pt = get_param(m_btn_set_on_click, 0);
                if pt.is_null() {
                    std::ptr::null_mut()
                } else {
                    cls_from_t(pt)
                }
            }
            _ => std::ptr::null_mut(),
        };
        if !k_btn_callback.is_null() {
            if let Some(cinit) = api.runtime_class_init {
                cinit(k_btn_callback);
            }
        }
        let m_cb_ctor = api.method(k_btn_callback, ".ctor", 2);
        let m_hdr_on_click_menu = api.method(k_hdr, "OnClickMenuButton", 0);
        let m_smf_on_click_log = api.method(k_smf, "OnClickLog", 0);
        let m_smf_on_click_menu = api.method(k_smf, "OnClickMenu", 0);
        let m_dhm_is_open = api.method(k_dhm, "IsOpen", 0);
        let m_dhm_clear_ref = api.method(k_dhm, "ClearDialogReference", 0);
        let m_dm_is_show = api.method(k_dlg_mgr, "get_IsShowDialog", 0);
        let cb_name = if k_btn_callback.is_null() {
            "null".to_string()
        } else {
            cstr((api.class_get_name)(k_btn_callback))
        };
        log(&format!(
            "delegate wiring: cb_class={cb_name} ctor={} set_on_click={} hdr_menu={} smf_log={} smf_menu={}",
            !Api::method_ptr_of(m_cb_ctor).is_null(),
            !Api::method_ptr_of(m_btn_set_on_click).is_null(),
            !m_hdr_on_click_menu.is_null(),
            !m_smf_on_click_log.is_null(),
            !m_smf_on_click_menu.is_null(),
        ));

        let m_sw = api.method(k_uscreen, "get_width", 0);
        let m_sh = api.method(k_uscreen, "get_height", 0);
        let p_sw = Api::method_ptr_of(m_sw);
        let p_sh = Api::method_ptr_of(m_sh);
        if p_sw.is_null() || p_sh.is_null() {
            log("ERROR: missing UnityEngine.Screen.get_width/get_height");
            return;
        }

        let m_set_res = api.find_method_param_type(k_uscreen, "SetResolution", 3, 2, "System.Boolean");
        let p_set_res = Api::method_ptr_of(m_set_res);
        log(&format!("UnityEngine.Screen.SetResolution(int,int,bool): ptr={:p}", p_set_res));

        let m_cam_get = api.method(k_cam, "get_rect_Injected", 1);
        let m_cam_set = api.method(k_cam, "set_rect_Injected", 1);
        let m_beh_en = api.method(k_beh, "set_enabled", 1);
        let m_dis_cam = api.method(k_steam, "DisableCamera", 0);
        let m_ui_crt = api.method(k_ui, "CreateRenderTextureFromScreen", 0);
        let m_ui_adj = api.method(k_ui, "AdjustSafeArea", 0);
        let m_set_pr = api.method(k_resize, "set_IsPreventReShape", 1);
        let m_tex_w = api.method(k_tex, "get_width", 0);
        let m_tex_h = api.method(k_tex, "get_height", 0);

        let handles = RuntimeHandles {
            runtime_invoke: api.runtime_invoke,
            field_static_get_value: api.field_static_get_value,
            field_static_set_value: api.field_static_set_value,
            gchandle_new_weakref: api.gchandle_new_weakref,
            gchandle_get_target: api.gchandle_get_target,
            gchandle_free: api.gchandle_free,
            f_screen_is_vertical,
            f_open_right_reserved,
            screen_get_width_fn: std::mem::transmute(p_sw),
            screen_get_width_m: m_sw,
            screen_get_height_fn: std::mem::transmute(p_sh),
            screen_get_height_m: m_sh,
            screen_set_res_fn: if p_set_res.is_null() { None } else { Some(std::mem::transmute(p_set_res)) },
            screen_set_res_m: m_set_res,
            cam_get_rect_fn: {
                let p = Api::method_ptr_of(m_cam_get);
                if p.is_null() { None } else { Some(std::mem::transmute(p)) }
            },
            cam_get_rect_m: m_cam_get,
            cam_set_rect_fn: {
                let p = Api::method_ptr_of(m_cam_set);
                if p.is_null() { None } else { Some(std::mem::transmute(p)) }
            },
            cam_set_rect_m: m_cam_set,
            beh_set_enabled_fn: {
                let p = Api::method_ptr_of(m_beh_en);
                if p.is_null() { None } else { Some(std::mem::transmute(p)) }
            },
            beh_set_enabled_m: m_beh_en,
            steam_disable_cam_fn: {
                let p = Api::method_ptr_of(m_dis_cam);
                if p.is_null() { None } else { Some(std::mem::transmute(p)) }
            },
            steam_disable_cam_m: m_dis_cam,
            ui_create_rt_fn: {
                let p = Api::method_ptr_of(m_ui_crt);
                if p.is_null() { None } else { Some(std::mem::transmute(p)) }
            },
            ui_create_rt_m: m_ui_crt,
            ui_adjust_safe_area_fn: {
                let p = Api::method_ptr_of(m_ui_adj);
                if p.is_null() { None } else { Some(std::mem::transmute(p)) }
            },
            ui_adjust_safe_area_m: m_ui_adj,
            set_prevent_reshape_fn: {
                let p = Api::method_ptr_of(m_set_pr);
                if p.is_null() { None } else { Some(std::mem::transmute(p)) }
            },
            set_prevent_reshape_m: m_set_pr,
            tex_get_width_m: m_tex_w,
            tex_get_height_m: m_tex_h,
            input_mouse_pos_fn: {
                let p = Api::method_ptr_of(m_input_mp);
                if p.is_null() { None } else { Some(std::mem::transmute(p)) }
            },
            input_mouse_pos_m: m_input_mp,
            cam_pixel_w_fn: {
                let p = Api::method_ptr_of(m_cam_pw);
                if p.is_null() { None } else { Some(std::mem::transmute(p)) }
            },
            cam_pixel_w_m: m_cam_pw,
            cam_pixel_h_fn: {
                let p = Api::method_ptr_of(m_cam_ph);
                if p.is_null() { None } else { Some(std::mem::transmute(p)) }
            },
            cam_pixel_h_m: m_cam_ph,
            cam_s2w_fn: {
                let p = Api::method_ptr_of(m_cam_s2w);
                if p.is_null() { None } else { Some(std::mem::transmute(p)) }
            },
            cam_s2w_m: m_cam_s2w,
            tf_inv_fn: {
                let p = Api::method_ptr_of(m_tf_inv);
                if p.is_null() { None } else { Some(std::mem::transmute(p)) }
            },
            tf_inv_m: m_tf_inv,
            off_tap_cam: api.instance_field_offset(k_tap, "_camera"),
            off_tap_cam_tf: api.instance_field_offset(k_tap, "_cameraTransform"),
            comp_get_go_fn: {
                let p = Api::method_ptr_of(m_comp_go);
                if p.is_null() { None } else { Some(std::mem::transmute(p)) }
            },
            comp_get_go_m: m_comp_go,
            go_active_self_fn: {
                let p = Api::method_ptr_of(m_go_act);
                if p.is_null() { None } else { Some(std::mem::transmute(p)) }
            },
            go_active_self_m: m_go_act,
            go_set_active_fn: {
                let p = Api::method_ptr_of(m_go_set_act);
                if p.is_null() { None } else { Some(std::mem::transmute(p)) }
            },
            go_set_active_m: m_go_set_act,
            sel_set_interactable_fn: {
                let p = Api::method_ptr_of(m_sel_set_int);
                if p.is_null() { None } else { Some(std::mem::transmute(p)) }
            },
            sel_set_interactable_m: m_sel_set_int,
            steam_close_dialog_fn: {
                let p = Api::method_ptr_of(m_steam_close_dlg);
                if p.is_null() { None } else { Some(std::mem::transmute(p)) }
            },
            steam_close_dialog_m: m_steam_close_dlg,
            steam_restore_band_fn: {
                let p = Api::method_ptr_of(m_steam_restore_band);
                if p.is_null() { None } else { Some(std::mem::transmute(p)) }
            },
            steam_restore_band_m: m_steam_restore_band,
            ori_wrapper_set_fn: {
                let p = Api::method_ptr_of(m_ori_wrap_set);
                if p.is_null() { None } else { Some(std::mem::transmute(p)) }
            },
            ori_wrapper_set_m: m_ori_wrap_set,
            dhm_is_open_fn: {
                let p = Api::method_ptr_of(m_dhm_is_open);
                if p.is_null() { None } else { Some(std::mem::transmute(p)) }
            },
            dhm_is_open_m: m_dhm_is_open,
            dhm_clear_ref_fn: {
                let p = Api::method_ptr_of(m_dhm_clear_ref);
                if p.is_null() { None } else { Some(std::mem::transmute(p)) }
            },
            dhm_clear_ref_m: m_dhm_clear_ref,
            dm_is_show_dialog_fn: {
                let p = Api::method_ptr_of(m_dm_is_show);
                if p.is_null() { None } else { Some(std::mem::transmute(p)) }
            },
            dm_is_show_dialog_m: m_dm_is_show,
            object_new: api.object_new,
            k_btn_callback,
            callback_ctor_fn: {
                let p = Api::method_ptr_of(m_cb_ctor);
                if p.is_null() { None } else { Some(std::mem::transmute(p)) }
            },
            callback_ctor_m: m_cb_ctor,
            btn_set_on_click_fn: {
                let p = Api::method_ptr_of(m_btn_set_on_click);
                if p.is_null() { None } else { Some(std::mem::transmute(p)) }
            },
            btn_set_on_click_m: m_btn_set_on_click,
            m_hdr_on_click_menu,
            m_smf_on_click_log,
            m_smf_on_click_menu,
            off_ui_header: api.instance_field_offset(k_ui, "_header"),
            off_ui_sm_footer: api.instance_field_offset(k_ui, "_singleModeFooter"),
            off_hdr_menu_btn: api.instance_field_offset(k_hdr, "_menuButton"),
            off_smf_log_btn: api.instance_field_offset(k_smf, "_logButton"),
            off_smf_menu_btn: api.instance_field_offset(k_smf, "_menuButton"),
            off_ui_steam: api.instance_field_offset(k_ui, "_steamUIManager"),
            off_ui_blit_cam: api.instance_field_offset(k_ui, "_uiToFrameBufferBlitCamera"),
            off_ui_texture: api.instance_field_offset(k_ui, "_uiTexture"),
            off_ui_left_rect: api.instance_field_offset(k_ui, "LEFT_RECT"),
            off_ui_center_rect: api.instance_field_offset(k_ui, "CENTER_RECT"),
            off_ui_right_rect: api.instance_field_offset(k_ui, "RIGHT_RECT"),
            off_ui_full_rect: api.instance_field_offset(k_ui, "FULL_RECT"),
            off_steam_tex_arr: api.instance_field_offset(k_steam, "_textureDataArray"),
            off_uidata_blit_cam: api.instance_field_offset(k_uidata, "_uiToFrameBufferBlitCamera"),
            off_uidata_left_rect: api.instance_field_offset(k_uidata, "LEFT_RECT"),
            off_uidata_right_rect: api.instance_field_offset(k_uidata, "RIGHT_RECT"),
            comp_get_tf_fn: {
                let p = Api::method_ptr_of(m_comp_tf);
                if p.is_null() { None } else { Some(std::mem::transmute(p)) }
            },
            comp_get_tf_m: m_comp_tf,
            rt_get_anchored_fn: {
                let p = Api::method_ptr_of(m_rt_get_anc);
                if p.is_null() { None } else { Some(std::mem::transmute(p)) }
            },
            rt_get_anchored_m: m_rt_get_anc,
            rt_set_anchored_fn: {
                let p = Api::method_ptr_of(m_rt_set_anc);
                if p.is_null() { None } else { Some(std::mem::transmute(p)) }
            },
            rt_set_anchored_m: m_rt_set_anc,
            rt_get_size_delta_fn: {
                let p = Api::method_ptr_of(m_rt_get_sd);
                if p.is_null() { None } else { Some(std::mem::transmute(p)) }
            },
            rt_get_size_delta_m: m_rt_get_sd,
            rt_set_size_delta_fn: {
                let p = Api::method_ptr_of(m_rt_set_sd);
                if p.is_null() { None } else { Some(std::mem::transmute(p)) }
            },
            rt_set_size_delta_m: m_rt_set_sd,
            m_cc_on_click_item_req,
            off_cc_item_req_btn: api.instance_field_offset(k_cc, "_itemRequestButton"),
            off_cc_stamp_btn: api.instance_field_offset(k_cc, "_stampButton"),
            off_cc_share_btn: api.instance_field_offset(k_cc, "_sharePartnerButton"),
            off_cc_input: api.instance_field_offset(k_cc, "_input"),
            off_cc_item_req_badge: api.instance_field_offset(k_cc, "_itemReqBadge"),
            off_cc_is_toggle: api.instance_field_offset(k_cc, "_isCircleItemRequestToggle"),
        };

        log(&format!(
            "offsets UIManager(steam={:?} cam={:?} tex={:?} L={:?} C={:?} R={:?} F={:?}) Steam(arr={:?}) UIData(cam={:?} L={:?} R={:?}) Tap(cam={:?} tf={:?})",
            handles.off_ui_steam,
            handles.off_ui_blit_cam,
            handles.off_ui_texture,
            handles.off_ui_left_rect,
            handles.off_ui_center_rect,
            handles.off_ui_right_rect,
            handles.off_ui_full_rect,
            handles.off_steam_tex_arr,
            handles.off_uidata_blit_cam,
            handles.off_uidata_left_rect,
            handles.off_uidata_right_rect,
            handles.off_tap_cam,
            handles.off_tap_cam_tf,
        ));
        let _ = HANDLES.set(handles);

        let k_im = api.find_class(dom, "UnityEngine.EventSystems", "GallopStandaloneInputModule");
        let k_gi = api.find_class(dom, "Gallop", "GallopInput");
        let k_dsm = api.find_class(dom, "Gallop", "DialogSingleModeTopMenu");
        let k_tvc = api.find_class(dom, "Gallop", "TitleViewController");
        let k_tvc_ori = api.find_nested_class(k_tvc, "<GetChangeViewOrientation>d__37");

        install_detour(
            "UIManager.SetUiToFrameBufferBlitCameraRect",
            api.method_ptr(k_ui, "SetUiToFrameBufferBlitCameraRect", 1),
            hk_set_blit_rect as FnSetBlitRect,
            &H_SET_BLIT_RECT,
        );
        install_detour(
            "UIManager.CreateRenderTextureFromScreen",
            api.method_ptr(k_ui, "CreateRenderTextureFromScreen", 0),
            hk_create_rt as FnCreateRT,
            &H_CREATE_RT,
        );
        install_detour(
            "SteamUIManager+UIData.SetEnable",
            api.method_ptr(k_uidata, "SetEnable", 1),
            hk_uidata_set_enable as FnUiDataSetEnable,
            &H_UIDATA_SET_ENABLE,
        );
        install_detour(
            "SteamUIManager.GetTouchPositionCameraType",
            api.method_ptr(k_steam, "GetTouchPositionCameraType", 1),
            hk_get_touch_cam_type as FnGetTouchCamType,
            &H_GET_TOUCH_CAM_TYPE,
        );
        install_detour(
            "SteamUIManager.GetTouchPositionOffsetX",
            api.method_ptr(k_steam, "GetTouchPositionOffsetX", 1),
            hk_get_touch_offset_x as FnGetTouchOffsetX,
            &H_GET_TOUCH_OFFSET_X,
        );
        install_detour(
            "StandaloneWindowResize.KeepAspectRatio",
            api.method_ptr(k_resize, "KeepAspectRatio", 2),
            hk_keep_aspect as FnKeepAspect,
            &H_KEEP_ASPECT,
        );
        install_detour(
            "StandaloneWindowResize.set_IsPreventReShape",
            api.method_ptr(k_resize, "set_IsPreventReShape", 1),
            hk_set_prevent_reshape as FnSetPreventReshape,
            &H_SET_PREVENT_RESHAPE,
        );
        install_detour(
            "StandaloneWindowResize.WndProc",
            api.method_ptr(k_resize, "WndProc", 4),
            hk_wndproc as FnWndProc,
            &H_WNDPROC,
        );
        install_detour(
            "DialogManager.PushSteamDialogSequence",
            api.method_ptr(k_dlg_mgr, "PushSteamDialogSequence", 1),
            hk_push_steam_dialog as FnPushSteamDialog,
            &H_PUSH_STEAM_DIALOG,
        );
        install_detour(
            "GallopStandaloneInputModule.AdjustSplitWindowTouchPos",
            api.method_ptr(k_im, "AdjustSplitWindowTouchPos", 1),
            hk_adjust_split_touch as FnAdjustSplitTouch,
            &H_ADJUST_SPLIT_TOUCH,
        );
        install_detour(
            "GallopInput.mousePosition",
            api.method_ptr(k_gi, "mousePosition", 0),
            hk_gallop_mouse_pos as FnGallopMousePos,
            &H_GALLOP_MOUSE_POS,
        );
        install_detour(
            "Gallop.Screen.get_Width",
            api.method_ptr(k_screen, "get_Width", 0),
            hk_screen_get_width as FnScreenGetWidth,
            &H_SCREEN_GET_WIDTH,
        );
        install_detour(
            "TapEffectController.AdjustTouchPosition",
            api.method_ptr(k_tap, "AdjustTouchPosition", 1),
            hk_tap_adjust_touch as FnTapAdjustTouch,
            &H_TAP_ADJUST_TOUCH,
        );
        install_detour(
            "Header.Initialize",
            api.method_ptr(k_hdr, "Initialize", 0),
            hk_header_init as FnHeaderInit,
            &H_HEADER_INIT,
        );
        install_detour(
            "Header.Show",
            api.method_ptr(k_hdr, "Show", 1),
            hk_header_show as FnHeaderShow,
            &H_HEADER_SHOW,
        );
        install_detour(
            "Header.OnClickMenuButton",
            api.method_ptr(k_hdr, "OnClickMenuButton", 0),
            hk_header_on_click_menu as FnHeaderOnClickMenu,
            &H_HEADER_ON_CLICK_MENU,
        );
        install_detour(
            "PartsSingleModeCommonFooter.Setup",
            api.method_ptr(k_smf, "Setup", 0),
            hk_smf_setup as FnSmFooterSetup,
            &H_SMF_SETUP,
        );
        install_detour(
            "PartsSingleModeCommonFooter.SetButtonEnable/4",
            api.method_ptr(k_smf, "SetButtonEnable", 4),
            hk_smf_set_btn_enable as FnSmFooterSetBtnEnable,
            &H_SMF_SET_BTN_ENABLE,
        );
        install_detour(
            "DialogHomeMenuMain.Open/4",
            api.method_ptr(k_dhm, "Open", 4),
            hk_home_menu_open as FnHomeMenuOpen,
            &H_HOME_MENU_OPEN,
        );
        install_detour(
            "PartsSingleModeCommonFooter.OnClickLog",
            api.method_ptr(k_smf, "OnClickLog", 0),
            hk_smf_on_click_log as FnSmfOnClick,
            &H_SMF_ON_CLICK_LOG,
        );
        install_detour(
            "PartsSingleModeCommonFooter.OnClickMenu",
            api.method_ptr(k_smf, "OnClickMenu", 0),
            hk_smf_on_click_menu as FnSmfOnClick,
            &H_SMF_ON_CLICK_MENU,
        );
        install_detour(
            "SingleModeLogDialog.PushDialog/3",
            api.method_ptr(k_sm_log, "PushDialog", 3),
            hk_sm_log_push as FnSmLogPush,
            &H_SM_LOG_PUSH,
        );
        install_detour(
            "DialogSingleModeTopMenu.SetupButtonPositions",
            api.method_ptr(k_dsm, "SetupButtonPositions", 0),
            hk_topmenu_setup_pos as FnTopMenuSetupPos,
            &H_TOPMENU_SETUP_POS,
        );
        install_detour(
            "DialogManager.ReserveOpenRightDialog",
            api.method_ptr(k_dlg_mgr, "ReserveOpenRightDialog", 0),
            hk_reserve_open_right_dialog as FnReserveRightDialog,
            &H_RESERVE_RIGHT_DIALOG,
        );
        install_detour(
            "DialogManager.InstantiateDialog",
            api.method_ptr(k_dlg_mgr, "InstantiateDialog", 1),
            hk_instantiate_dialog as FnInstantiateDialog,
            &H_INSTANTIATE_DIALOG,
        );
        install_detour(
            "TitleViewController.<GetChangeViewOrientation>d__37.MoveNext",
            api.method_ptr(k_tvc_ori, "MoveNext", 0),
            hk_title_ori_movenext as FnTitleOriMoveNext,
            &H_TITLE_ORI_MOVENEXT,
        );
        install_detour(
            "CircleChat.Initialize",
            api.method_ptr(k_cc, "Initialize", 0),
            hk_cc_init as FnCircleChatVoid,
            &H_CC_INIT,
        );
        install_detour(
            "CircleChat.SettingPartnerShareButton",
            api.method_ptr(k_cc, "SettingPartnerShareButton", 0),
            hk_cc_setting_partner as FnCircleChatVoid,
            &H_CC_SETTING_PARTNER,
        );
        install_detour(
            "CircleChat.UpdateItemRequestStatus",
            api.method_ptr(k_cc, "UpdateItemRequestStatus", 0),
            hk_cc_update_item_req as FnCircleChatVoid,
            &H_CC_UPDATE_ITEM_REQ,
        );
        install_detour(
            "CircleChat.OnClickItemRequest",
            api.method_ptr(k_cc, "OnClickItemRequest", 0),
            hk_cc_on_click_item_req as FnCircleChatVoid,
            &H_CC_ON_CLICK_ITEM_REQ,
        );
        install_detour(
            "DialogCircleItemRequest.GetFormType",
            api.method_ptr(k_dcir, "GetFormType", 0),
            hk_dcir_form_type as FnDialogGetEnum,
            &H_DCIR_FORM_TYPE,
        );
        install_detour(
            "DialogCircleItemRequestToggle.GetFormType",
            api.method_ptr(k_dcirt, "GetFormType", 0),
            hk_dcirt_form_type as FnDialogGetEnum,
            &H_DCIRT_FORM_TYPE,
        );
        install_detour(
            "DialogCircleItemRequestDetail.GetFormType",
            api.method_ptr(k_dcird, "GetFormType", 0),
            hk_dcird_form_type as FnDialogGetEnum,
            &H_DCIRD_FORM_TYPE,
        );

    });
    unsafe {
        (api.thread_detach)(thread);
    }

    log("all hooks attempted; starting hotkey watcher");
    hotkey_loop();
}

#[no_mangle]
pub unsafe extern "system" fn DllMain(hinst: HMODULE, reason: u32, _reserved: *mut c_void) -> i32 {
    if reason == 1 {
        DisableThreadLibraryCalls(hinst);
        if !STARTED.swap(true, Ordering::SeqCst) {
            let _ = std::thread::Builder::new()
                .name("uma_portrait".to_string())
                .spawn(|| {
                    seh::guard_void("uma_portrait::boot", boot);
                });
        }
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrip() {
        let cfg = Config {
            portrait_enabled: false,
            use_9_16: false,
            always_on_top: true,
            portrait_x: Some(120),
            portrait_y: Some(40),
            portrait_w: Some(540),
            portrait_h: Some(720),
            landscape_x: Some(-10),
            landscape_y: Some(25),
            landscape_w: Some(1600),
            landscape_h: Some(900),
        };
        let text = cfg.serialize();
        let parsed = Config::parse(&text);
        assert_eq!(parsed, cfg);
    }

    #[test]
    fn config_parse_ignores_comments_and_bad_lines() {
        let text = r#"
# comment line
portrait_enabled = maybe
aspect = 16:9
always_on_top = yes
portrait_x = not_a_number
portrait_w = 600
unknown_key = 123
no_equals_sign
"#;
        let parsed = Config::parse(text);
        assert!(parsed.portrait_enabled);
        assert!(parsed.use_9_16);
        assert!(parsed.always_on_top);
        assert_eq!(parsed.portrait_x, None);
        assert_eq!(parsed.portrait_w, Some(600));
        assert_eq!(parsed.landscape_w, None);
    }

    #[test]
    fn clamp_pos_keeps_window_inside_work_area() {
        let work = WinRect { left: 0, top: 0, right: 1920, bottom: 1040 };
        assert_eq!(clamp_pos_to_work_area(-50, -20, 500, 900, work), (0, 0));
        assert_eq!(clamp_pos_to_work_area(1800, 500, 500, 900, work), (1420, 140));
        assert_eq!(clamp_pos_to_work_area(200, 50, 500, 900, work), (200, 50));
        // Window larger than work area anchors to top-left
        assert_eq!(clamp_pos_to_work_area(100, 100, 2200, 1200, work), (0, 0));
    }

    #[test]
    fn enforce_sizing_rect_clamps_overshoot_and_keeps_aspect() {
        let aspect = 9.0 / 16.0;
        let (dw, dh) = (16, 39);
        let (lim_cw, lim_ch) = (562, 1000);

        // Dragging right edge way past monitor width clamps to max portrait size & keeps 9:16
        let mut r = WinRect { left: 100, top: 20, right: 100 + 1920 + dw, bottom: 20 + 700 + dh };
        enforce_sizing_rect(WMSZ_RIGHT, &mut r, dw, dh, aspect, 360.0, 480.0, lim_cw, lim_ch);
        let cw = (r.right - r.left) - dw;
        let ch = (r.bottom - r.top) - dh;
        assert!(cw <= lim_cw && ch <= lim_ch, "got {cw}x{ch}");
        assert!((((cw as f32) / (ch as f32)) - aspect).abs() < 0.01, "aspect drift: {cw}/{ch}");

        // Dragging corner past both limits clamps within monitor limits & keeps 9:16
        let mut r2 = WinRect { left: 0, top: 0, right: 1920 + dw, bottom: 1400 + dh };
        enforce_sizing_rect(WMSZ_BOTTOMRIGHT, &mut r2, dw, dh, aspect, 360.0, 480.0, lim_cw, lim_ch);
        let cw2 = (r2.right - r2.left) - dw;
        let ch2 = (r2.bottom - r2.top) - dh;
        assert!(cw2 <= lim_cw && ch2 <= lim_ch, "got {cw2}x{ch2}");
        assert!((((cw2 as f32) / (ch2 as f32)) - aspect).abs() < 0.01, "aspect drift: {cw2}/{ch2}");

        // Dragging smaller than minimum clamps to exact-aspect minimum size (JP-style small floor)
        let mut r3 = WinRect { left: 100, top: 100, right: 200, bottom: 200 };
        enforce_sizing_rect(WMSZ_BOTTOMRIGHT, &mut r3, dw, dh, aspect, 180.0, 320.0, lim_cw, lim_ch);
        let cw3 = (r3.right - r3.left) - dw;
        let ch3 = (r3.bottom - r3.top) - dh;
        assert!(cw3 >= 180 && ch3 >= 320, "got {cw3}x{ch3}");
        assert!((((cw3 as f32) / (ch3 as f32)) - aspect).abs() < 0.01, "aspect drift: {cw3}/{ch3}");
    }
}
