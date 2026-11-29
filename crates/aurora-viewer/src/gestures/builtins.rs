// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llcharacter/llanimationstates.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Firestorm gUserAnimStates (llanimationstates.cpp, LGPL 2.1).
use uuid::Uuid;
pub const ANIMATIONS: &[(&str, Uuid)] = &[
    (
        "gesture-builtin-express-afraid",
        Uuid::from_u128(0x6b61c8e847470d7512d7e49ff207a4ca),
    ),
    ("gesture-builtin-express-anger", Uuid::from_u128(0x5747a48e073ec331f6f37c2149613d3e)),
    ("gesture-builtin-away", Uuid::from_u128(0xfd03713485d4f24172c64f42164fedee)),
    ("gesture-builtin-backflip", Uuid::from_u128(0xc4ca618891274f31015823c4e2f93304)),
    ("gesture-builtin-express-laugh", Uuid::from_u128(0x18b3a4b5b463bd48e4b671eaac76c515)),
    (
        "gesture-builtin-express-toothsmile",
        Uuid::from_u128(0xb92ec1a5e7cea76b2b05bcdb9311417e),
    ),
    ("gesture-builtin-blowkiss", Uuid::from_u128(0xdb84829b462cee831e279bbee66bd624)),
    ("gesture-builtin-express-bored", Uuid::from_u128(0xb906c4ba703b194032a30c7f7d791510)),
    ("gesture-builtin-bow", Uuid::from_u128(0x82e99230c90614034d9c3889dd98daba)),
    ("gesture-builtin-clap", Uuid::from_u128(0x9b0c1c4e8ac77969149428c874c4f668)),
    ("gesture-builtin-courtbow", Uuid::from_u128(0x9ba1c94208bee43afb2916ad440efc50)),
    ("gesture-builtin-express-cry", Uuid::from_u128(0x92624d3e1068f1aaa5ec8244585193ed)),
    ("gesture-builtin-dance1", Uuid::from_u128(0xb68a3d7cde9efc87eec8543d787e5b0d)),
    ("gesture-builtin-dance2", Uuid::from_u128(0x928cae18e31d76fd9cc92f55160ff818)),
    ("gesture-builtin-dance3", Uuid::from_u128(0x3004777810ea1af768814db7a3a5a114)),
    ("gesture-builtin-dance4", Uuid::from_u128(0x951469f4c7b2c8189deead7eea8c30b7)),
    ("gesture-builtin-dance5", Uuid::from_u128(0x4bd69a1d1114a0b4625f84e0a5237155)),
    ("gesture-builtin-dance6", Uuid::from_u128(0xcd28b69b9c95bb783f948d605ff1bb12)),
    ("gesture-builtin-dance7", Uuid::from_u128(0xa54d8ee228bb80a97f0c7afbbe24a5d6)),
    ("gesture-builtin-dance8", Uuid::from_u128(0xb0dc417c1f11af362e807e7489fa7cdc)),
    (
        "gesture-builtin-express-disdain",
        Uuid::from_u128(0xd4416ff109d3300f41831b68a19b9fc1),
    ),
    ("gesture-builtin-drink", Uuid::from_u128(0x0f86e355dd31a61cfdb03a96b9aad05f)),
    (
        "gesture-builtin-express-embarrased",
        Uuid::from_u128(0x514af4889051044ab3fcd4dbf76377c6),
    ),
    (
        "gesture-builtin-angry-fingerwag",
        Uuid::from_u128(0xc1bc7f363ba0d844f93c93be945d644f),
    ),
    ("gesture-builtin-fist-pump", Uuid::from_u128(0x7db00ccdf380f3ee439d61968ec69c8a)),
    ("gesture-builtin-yoga-float", Uuid::from_u128(0x42ecd00b9947a97c400abbc9174c7aeb)),
    ("gesture-builtin-express-frown", Uuid::from_u128(0xfee3df48fa3d10151e26a205810e3001)),
    ("gesture-builtin-impatient", Uuid::from_u128(0x5ea3991fc293392e686091dfa01278a3)),
    ("gesture-builtin-jumpforjoy", Uuid::from_u128(0x709ea28e1573c0238bf8520c8bc637fa)),
    ("gesture-builtin-kissmybutt", Uuid::from_u128(0x199994063a3ad58ca2acd72e555dcf51)),
    ("gesture-builtin-express-kiss", Uuid::from_u128(0x1e8d90cca84ee135884c7c82c8b03a14)),
    ("gesture-builtin-laugh-short", Uuid::from_u128(0xca5b3f1431947a2bc894aa699b718d1f)),
    ("gesture-builtin-musclebeach", Uuid::from_u128(0x315c3a41a5f30ba427daf893f769e69b)),
    ("gesture-builtin-no-unhappy", Uuid::from_u128(0xd83fa0e597ed7eb2e7987bd006215cb4)),
    ("gesture-builtin-no-head", Uuid::from_u128(0x5a977ed97f7244e94c4c6e913df8ae74)),
    ("gesture-builtin-nyanya", Uuid::from_u128(0xf061723d0a18754f66ee29a44795a32f)),
    ("gesture-builtin-punch-onetwo", Uuid::from_u128(0xeefc79bedaaea2398c04890f5d23654a)),
    (
        "gesture-builtin-express-open-mouth",
        Uuid::from_u128(0xd63bc1f9fc819625a0c6007176d82eb7),
    ),
    ("gesture-builtin-peace", Uuid::from_u128(0xb312b10e65aba0a48b3c1326ea8e3ed9)),
    ("gesture-builtin-point-you", Uuid::from_u128(0xec952cca61efaa3b27894d1344f016de)),
    ("gesture-builtin-point-me", Uuid::from_u128(0x17c024cceef2f6a035279869876d7752)),
    ("gesture-builtin-punch-l", Uuid::from_u128(0xf3300ad934621d0720440fef80062da0)),
    ("gesture-builtin-punch-r", Uuid::from_u128(0xc8e42d3273106906c903cab5d4a34656)),
    ("gesture-builtin-rps-countdown", Uuid::from_u128(0x35db4f7e28c26679cea93ee108f7fc7f)),
    ("gesture-builtin-rps-paper", Uuid::from_u128(0x0836b67f7f7bf37bc00a460dc1521f5a)),
    ("gesture-builtin-rps-rock", Uuid::from_u128(0x42dd95d50bc66392f650777304946c0f)),
    ("gesture-builtin-rps-scissors", Uuid::from_u128(0x16803a9f5140e0424d7bd28ba247c325)),
    (
        "gesture-builtin-express-repulsed",
        Uuid::from_u128(0xf76cda9441d4a2292872e0296e58afe1),
    ),
    (
        "gesture-builtin-kick-roundhouse-r",
        Uuid::from_u128(0x49aea43b5ac38a44b59596100af0beda),
    ),
    ("gesture-builtin-express-sad", Uuid::from_u128(0x0eb702e2cc5a9a8856a5661a55c0676a)),
    ("gesture-builtin-salute", Uuid::from_u128(0xcd7668a67011d7e2ead8fc69eff1a104)),
    ("gesture-builtin-shout", Uuid::from_u128(0x6bd018604ebd127abb3dd1427e8e0c42)),
    ("gesture-builtin-express-shrug", Uuid::from_u128(0x70ea714f3a97d7421b01590a8fcd1db5)),
    ("gesture-builtin-express-smile", Uuid::from_u128(0xb7c7c833e3d3c4e39fc0131237446312)),
    ("gesture-builtin-smoke-idle", Uuid::from_u128(0xd2f2ee588ad106c9d8d33827ba31567a)),
    ("gesture-builtin-smoke-inhale", Uuid::from_u128(0x6802d55349da07789f851599a2266526)),
    (
        "gesture-builtin-smoke-throw-down",
        Uuid::from_u128(0x0a9fb9708b449114d3a9bf69cfe804d6),
    ),
    (
        "gesture-builtin-express-surprise",
        Uuid::from_u128(0x313b9881430273c0c7d00e7a36b6c224),
    ),
    (
        "gesture-builtin-sword-strike-r",
        Uuid::from_u128(0x854286806bf93e64b4896f81087c24bd),
    ),
    ("gesture-builtin-angry-tantrum", Uuid::from_u128(0x110006943f41adc2606beee1d66f3724)),
    (
        "gesture-builtin-express-tongue-out",
        Uuid::from_u128(0x835965c67f2fbda25deb2478737f91bf),
    ),
    ("gesture-builtin-hello", Uuid::from_u128(0x9b29cd61c45b5689ded291756b8d76a9)),
    ("gesture-builtin-whisper", Uuid::from_u128(0x7693f26806c7ea71fa212b30d6533f8f)),
    ("gesture-builtin-whistle", Uuid::from_u128(0xb1ed7982c68ea982756152a88a5298c0)),
    ("gesture-builtin-express-wink", Uuid::from_u128(0x869ecdada44b671e326656aef2e3ac2e)),
    (
        "gesture-builtin-wink-hollywood",
        Uuid::from_u128(0xc0c4030fc02b49de24ba2331f43fe41c),
    ),
    ("gesture-builtin-express-worry", Uuid::from_u128(0x9c05e5c76f076ca4ed5ab230390c3950)),
    ("gesture-builtin-yes-happy", Uuid::from_u128(0xb8c8b2a3900817713bfc90924955ab2d)),
    ("gesture-builtin-yes-head", Uuid::from_u128(0x15dd911dbe82285626db27659b142875)),
];
