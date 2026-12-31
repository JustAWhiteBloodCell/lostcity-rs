//! Packet opcodes and sizes for revision 289.

/// Client revision sent at login.
pub const REVISION: i32 = 289;

/// Server to client.
pub mod server {
    pub const IF_OPENCHAT: u8 = 81;
    pub const IF_OPENMAIN_SIDE: u8 = 55;
    pub const IF_CLOSE: u8 = 23;
    pub const IF_SETICON: u8 = 63;
    pub const IF_SHOWICON: u8 = 189;
    pub const IF_OPENMAIN: u8 = 119;
    pub const IF_OPENSIDE: u8 = 252;
    pub const IF_OPENOVERLAY: u8 = 127;
    pub const IF_SETCOLOUR: u8 = 160;
    pub const IF_SETHIDE: u8 = 138;
    pub const IF_SETOBJECT: u8 = 18;
    pub const IF_SETMODEL: u8 = 222;
    pub const IF_SETANIM: u8 = 211;
    pub const IF_SETPLAYERHEAD: u8 = 30;
    pub const IF_SETTEXT: u8 = 59;
    pub const IF_SETNPCHEAD: u8 = 244;
    pub const IF_SETPOSITION: u8 = 79;
    pub const IF_SETSCROLLPOS: u8 = 184;
    pub const TUT_FLASH: u8 = 181;
    pub const TUT_OPEN: u8 = 12;
    pub const UPDATE_INV_STOP_TRANSMIT: u8 = 28;
    pub const UPDATE_INV_FULL: u8 = 107;
    pub const UPDATE_INV_PARTIAL: u8 = 76;
    pub const CAM_LOOKAT: u8 = 82;
    pub const CAM_SHAKE: u8 = 208;
    pub const CAM_MOVETO: u8 = 73;
    pub const CAM_RESET: u8 = 133;
    pub const NPC_INFO: u8 = 65;
    pub const PLAYER_INFO: u8 = 188;
    pub const FRIENDLIST_LOADED: u8 = 235;
    pub const MESSAGE_GAME: u8 = 196;
    pub const UPDATE_IGNORELIST: u8 = 47;
    pub const CHAT_FILTER_SETTINGS: u8 = 13;
    pub const MESSAGE_PRIVATE: u8 = 243;
    pub const UPDATE_FRIENDLIST: u8 = 168;
    pub const UNSET_MAP_FLAG: u8 = 164;
    pub const UPDATE_RUNWEIGHT: u8 = 46;
    pub const HINT_ARROW: u8 = 115;
    pub const UPDATE_REBOOT_TIMER: u8 = 204;
    pub const UPDATE_STAT: u8 = 154;
    pub const UPDATE_RUNENERGY: u8 = 195;
    pub const RESET_ANIMS: u8 = 201;
    pub const UPDATE_PID: u8 = 120;
    pub const LAST_LOGIN_INFO: u8 = 253;
    pub const LOGOUT: u8 = 121;
    pub const P_COUNTDIALOG: u8 = 35;
    pub const SET_MULTIWAY: u8 = 247;
    pub const SET_PLAYER_OP: u8 = 21;
    pub const MINIMAP_TOGGLE: u8 = 136;
    pub const REBUILD_NORMAL: u8 = 219;
    pub const VARP_SMALL: u8 = 75;
    pub const VARP_LARGE: u8 = 97;
    pub const VARP_SYNC: u8 = 172;
    pub const SYNTH_SOUND: u8 = 177;
    pub const MIDI_SONG: u8 = 187;
    pub const MIDI_JINGLE: u8 = 29;
    pub const UPDATE_ZONE_PARTIAL_FOLLOWS: u8 = 155;
    pub const UPDATE_ZONE_FULL_FOLLOWS: u8 = 144;
    pub const UPDATE_ZONE_PARTIAL_ENCLOSED: u8 = 112;
    pub const P_LOCMERGE: u8 = 83;
    pub const LOC_ANIM: u8 = 106;
    pub const OBJ_DEL: u8 = 71;
    pub const OBJ_REVEAL: u8 = 176;
    pub const LOC_ADD_CHANGE: u8 = 90;
    pub const MAP_PROJANIM: u8 = 87;
    pub const LOC_DEL: u8 = 194;
    pub const OBJ_COUNT: u8 = 117;
    pub const MAP_ANIM: u8 = 233;
    pub const OBJ_ADD: u8 = 60;
    pub const SOUND_AREA: u8 = 91;
    /// Not part of the revision: rs-sdk added it.
    pub const MESSAGE_WORLD: u8 = 255;
}

/// Client to server.
pub mod client {
    // Input telemetry and the anti-cheat counters are not implemented, so they are not listed.
    pub const NO_TIMEOUT: u8 = 181;
    pub const EVENT_MOUSE_CLICK: u8 = 224;
    pub const EVENT_MOUSE_MOVE: u8 = 229;
    pub const EVENT_APPLET_FOCUS: u8 = 149;
    pub const EVENT_CAMERA_POSITION: u8 = 193;
    pub const MOVE_MINIMAPCLICK: u8 = 236;
    pub const OPOBJ1: u8 = 97;
    pub const OPOBJ2: u8 = 4;
    pub const OPOBJ3: u8 = 110;
    pub const OPOBJ4: u8 = 147;
    pub const OPOBJ5: u8 = 22;
    pub const OPOBJT: u8 = 241;
    pub const OPOBJU: u8 = 55;
    pub const OPNPC1: u8 = 252;
    pub const OPNPC2: u8 = 21;
    pub const OPNPC3: u8 = 178;
    pub const OPNPC4: u8 = 30;
    pub const OPNPC5: u8 = 247;
    pub const OPNPCT: u8 = 108;
    pub const OPNPCU: u8 = 160;
    pub const OPLOC1: u8 = 10;
    pub const OPLOC2: u8 = 45;
    pub const OPLOC3: u8 = 196;
    pub const OPLOC4: u8 = 53;
    pub const OPLOC5: u8 = 126;
    pub const OPLOCT: u8 = 218;
    pub const OPLOCU: u8 = 184;
    pub const OPPLAYER1: u8 = 220;
    pub const OPPLAYER2: u8 = 51;
    pub const OPPLAYER3: u8 = 13;
    pub const OPPLAYER4: u8 = 189;
    pub const OPPLAYER5: u8 = 69;
    pub const OPPLAYERT: u8 = 138;
    pub const OPPLAYERU: u8 = 16;
    pub const OPHELD1: u8 = 76;
    pub const OPHELD2: u8 = 177;
    pub const OPHELD3: u8 = 40;
    pub const OPHELD4: u8 = 191;
    pub const OPHELD5: u8 = 79;
    pub const OPHELDT: u8 = 112;
    pub const OPHELDU: u8 = 200;
    pub const INV_BUTTON1: u8 = 44;
    pub const INV_BUTTON2: u8 = 111;
    pub const INV_BUTTON3: u8 = 124;
    pub const INV_BUTTON4: u8 = 248;
    pub const INV_BUTTON5: u8 = 227;
    pub const IF_BUTTON: u8 = 86;
    pub const RESUME_PAUSEBUTTON: u8 = 166;
    pub const CLOSE_MODAL: u8 = 93;
    pub const RESUME_P_COUNTDIALOG: u8 = 180;
    pub const TUT_CLICKSIDE: u8 = 146;
    pub const MAP_BUILD_COMPLETE: u8 = 214;
    pub const MOVE_OPCLICK: u8 = 67;
    pub const SEND_SNAPSHOT: u8 = 94;
    pub const INV_BUTTOND: u8 = 253;
    pub const IGNORELIST_DEL: u8 = 251;
    pub const IGNORELIST_ADD: u8 = 192;
    pub const IDK_SAVEDESIGN: u8 = 27;
    pub const CHAT_SETMODE: u8 = 161;
    pub const MESSAGE_PRIVATE: u8 = 107;
    pub const FRIENDLIST_DEL: u8 = 203;
    pub const FRIENDLIST_ADD: u8 = 235;
    pub const CLIENT_CHEAT: u8 = 34;
    pub const MESSAGE_PUBLIC: u8 = 156;
    pub const MOVE_GAMECLICK: u8 = 234;
}

/// Body size per server opcode; -1 and -2 mean a one or two byte length follows.
#[rustfmt::skip]
pub const SIZES: [i8; 256] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 3, 0, 0,
    0, 0, 6, 0, 0, -1, 0, 0, 0, 0, 0, 0, 2, 4, 2, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, -2,
    0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0, -2, 5, 0, 0, 3,
    0, -2, 0, 0, 0, 0, 0, 3, 0, 6, 0, 3, -2, 0, 0, 6,
    0, 2, 6, 14, 0, 0, 0, 15, 0, 0, 4, 4, 0, 0, 0, 0,
    0, 6, 0, 0, 0, 0, 0, 0, 0, 0, 4, -2, 0, 0, 0, 0,
    -2, 0, 0, 6, 0, 7, 0, 2, 3, 0, 6, 0, 0, 0, 0, 2,
    0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 3, 0, 0, 0, 0, 0,
    2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 6, 2, 0, 0, 0, 0,
    4, 0, 0, 0, 0, 0, 0, 0, 9, 0, 0, 0, 0, 0, 0, 0,
    7, 5, 0, 0, 0, 1, 0, 0, 4, 0, 0, 2, -2, 1, 0, 0,
    0, 0, 2, 1, -1, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0,
    4, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 4, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 6, 0, 1, 0, 0, 0, 0,
    0, 0, 0, -1, 4, 0, 0, 1, 0, 0, 0, 0, 2, 10, 0, -1,
];
