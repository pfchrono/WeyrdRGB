//! Ready-made looks: colours that suit well-known games, and moods for any other. The exe names are
//! those of Discord's public list of games, or were seen in the games' folders.

use super::Look;

pub struct Known {
    pub name: &'static str,
    /// lower case; the first one stands for the game in the settings
    pub exes: &'static [&'static str],
    look: Colors,
}

/// Effect, first and second colour, speed.
type Colors = (&'static str, &'static str, &'static str, i32);

fn look((fx, c1, c2, speed): Colors) -> Look {
    Look { fx: fx.into(), c1: c1.into(), c2: c2.into(), speed }
}

impl Known {
    pub fn look(&self) -> Look {
        look(self.look)
    }
}

/// The game of an exe name (lower case).
pub fn of(exe: &str) -> Option<&'static Known> {
    KNOWN.iter().find(|k| k.exes.contains(&exe))
}

pub fn mood(id: &str) -> Option<Look> {
    MOODS.iter().find(|m| m.0 == id).map(|m| look(m.2))
}

/// id, name, look
pub const MOODS: &[(&str, &str, Colors)] = &[
    ("shooter", "Shooter", ("wipe", "#FF5A00", "#003CFF", 35)),
    ("space", "Space", ("fade", "#2000FF", "#8A2BFF", 25)),
    ("fantasy", "Fantasy", ("wave", "#FFB000", "#6A00FF", 30)),
    ("horror", "Horror", ("heartbeat", "#B00000", "#000000", 30)),
    ("racing", "Racing", ("chase", "#FF0000", "#FFFFFF", 65)),
    ("neon", "Neon city", ("wave", "#FF00A0", "#00E5FF", 45)),
    ("forest", "Forest", ("fade", "#00A020", "#A0C800", 25)),
    ("sea", "Sea", ("ocean", "#0060FF", "#00FFC8", 40)),
    ("blaze", "Blaze", ("fire", "#FF5A00", "#FFC800", 50)),
    ("cozy", "Cozy", ("breathe", "#FF8A20", "#FFC800", 20)),
];

const fn g(name: &'static str, exes: &'static [&'static str], fx: &'static str, c1: &'static str, c2: &'static str, speed: i32) -> Known {
    Known { name, exes, look: (fx, c1, c2, speed) }
}

/// By name.
pub const KNOWN: &[Known] = &[
    g("Alan Wake", &["alanwake.exe"], "breathe", "#FFC060", "#000000", 20),
    g("Among Us", &["among us.exe"], "wave", "#FF0000", "#00E5FF", 35),
    g("Apex Legends", &["r5apex_dx12.exe", "r5apex.exe"], "wipe", "#FF1E00", "#FF9000", 40),
    g("ARC Raiders", &["pioneergame.exe"], "wave", "#FF4000", "#00C8FF", 35),
    g("Armored Core VI", &["armoredcore6.exe"], "fade", "#FF3000", "#FFA000", 35),
    g("Balatro", &["balatro.exe"], "fade", "#FF2040", "#0070FF", 30),
    g("Baldur's Gate 3", &["bg3.exe", "bg3_dx11.exe"], "wave", "#B00020", "#FFA000", 25),
    g("Battlefield 2042", &["bf2042.exe"], "wipe", "#00FFC8", "#0040FF", 35),
    g("Battlefield 6", &["bf6.exe"], "wipe", "#FF5A00", "#0050FF", 35),
    g("Battlefield V", &["bfv.exe"], "fade", "#FFA020", "#4060FF", 30),
    g("Black Myth: Wukong", &["b1-win64-shipping.exe"], "wave", "#FFB000", "#C01000", 25),
    g("Bloodstained", &["bloodstainedrotn-win64-shipping.exe"], "fade", "#C00030", "#5000FF", 25),
    g("Borderlands 3", &["borderlands3.exe"], "wave", "#FFC800", "#FF5A00", 45),
    g("Borderlands 4", &["borderlands4.exe"], "wave", "#FFC800", "#8A2BFF", 45),
    g("Call of Duty", &["cod.exe", "cod25-cod.exe", "cod26-cod.exe"], "wipe", "#30FF00", "#FF6000", 35),
    g("Clair Obscur: Expedition 33", &["sandfall-win64-shipping.exe", "sandfall-wingdk-shipping.exe"], "wave", "#FFC860", "#0030A0", 20),
    g("Control", &["control_dx12.exe", "control_dx11.exe"], "breathe", "#FF0000", "#000000", 25),
    g("Counter-Strike 2", &["cs2.exe"], "gradient", "#FF9000", "#0060FF", 50),
    g("Cuphead", &["cuphead.exe"], "wave", "#FF2000", "#0080FF", 45),
    g("Cyberpunk 2077", &["cyberpunk2077.exe"], "wave", "#FFE600", "#00E5FF", 45),
    g("Dark Souls III", &["darksoulsiii.exe"], "fire", "#FF5A00", "#FFC800", 30),
    g("Dead by Daylight", &["deadbydaylight-win64-shipping.exe", "deadbydaylight-egs-shipping.exe"], "heartbeat", "#C00000", "#000000", 35),
    g("Death Stranding", &["ds.exe"], "breathe", "#00A0FF", "#000000", 20),
    g("Deep Rock Galactic", &["fsd-win64-shipping.exe"], "wave", "#FFA000", "#00C8FF", 35),
    g("Destiny 2", &["destiny2.exe"], "wave", "#00A0FF", "#6A00FF", 30),
    g("Diablo IV", &["diablo iv.exe"], "fire", "#FF2000", "#FF8000", 40),
    g("Divinity: Original Sin 2", &["eocapp.exe"], "wave", "#8A2BFF", "#00C060", 25),
    g("DOOM Eternal", &["doometernalx64vk.exe"], "fire", "#FF3000", "#FFC800", 70),
    g("DOOM: The Dark Ages", &["doomthedarkages.exe"], "wave", "#FF3000", "#30FF00", 45),
    g("Dota 2", &["dota2.exe"], "gradient", "#30FF00", "#FF0000", 50),
    g("Dragon's Dogma", &["ddda.exe"], "fade", "#FF3000", "#FFB040", 25),
    g("Dune: Awakening", &["dunesandbox-win64-shipping.exe"], "wave", "#FF8000", "#0060FF", 20),
    g("Dying Light 2", &["dyinglightgame_x64_rwdi.exe"], "fade", "#FFB000", "#6A00FF", 30),
    g("Elden Ring", &["eldenring.exe"], "breathe", "#FFB020", "#000000", 20),
    g("Elden Ring Nightreign", &["nightreign.exe"], "fade", "#0030FF", "#FFB020", 25),
    g("Escape from Tarkov", &["escapefromtarkov.exe"], "static", "#FFC890", "#000000", 50),
    g("Euro Truck Simulator 2", &["eurotrucks2.exe"], "gradient", "#FF8000", "#FFFFFF", 50),
    g("Factorio", &["factorio.exe"], "chase", "#FF8000", "#303030", 35),
    g("Fallout 4", &["fallout4.exe"], "breathe", "#20FF40", "#000000", 20),
    g("Fallout 76", &["fallout76.exe"], "fade", "#FFC800", "#0050FF", 25),
    g("Final Fantasy VI", &["final fantasy vi.exe"], "fade", "#C02060", "#4060FF", 20),
    g("Final Fantasy VIII", &["ffviii.exe"], "fade", "#0050FF", "#FF8020", 20),
    g("Final Fantasy XIV", &["ffxiv_dx11.exe", "ffxiv.exe"], "wave", "#0060FF", "#00FFE0", 25),
    g("Final Fantasy XV", &["ffxv_s.exe"], "fade", "#0040FF", "#00C8FF", 20),
    g("Fortnite", &["fortniteclient-win64-shipping.exe"], "wave", "#A000FF", "#00C8FF", 50),
    g("Forza Horizon 5", &["forzahorizon5.exe"], "chase", "#FF0080", "#FFB000", 65),
    g("Forza Horizon 6", &["forzahorizon6.exe"], "chase", "#FF2060", "#00C8FF", 65),
    g("Genshin Impact", &["genshinimpact.exe"], "wave", "#00E5C0", "#FFD060", 30),
    g("Ghost of Tsushima", &["ghostoftsushima.exe"], "fade", "#FF2000", "#FFC060", 20),
    g("God of War", &["gow.exe"], "wave", "#00A0FF", "#FF2000", 25),
    g("God of War Ragnarök", &["gowr.exe"], "wave", "#00C8FF", "#FF4000", 25),
    g("Grand Theft Auto V", &["gta5_enhanced.exe", "gta5.exe"], "gradient", "#FF50A0", "#30FF50", 50),
    g("Guild Wars 2", &["gw2-64.exe", "gw2.exe"], "wave", "#FF1000", "#FF8000", 25),
    g("Hades", &["hades.exe"], "fire", "#FF3000", "#FFA000", 50),
    g("Hades II", &["hades2.exe"], "wave", "#30FF60", "#8A2BFF", 35),
    g("Half-Life: Alyx", &["hlvr.exe"], "fade", "#FF8000", "#00A0FF", 25),
    g("Halo Infinite", &["haloinfinite.exe"], "wave", "#30C020", "#00A0FF", 30),
    g("Helldivers 2", &["helldivers2.exe"], "wipe", "#FFE000", "#0050FF", 35),
    g("Hogwarts Legacy", &["hogwartslegacy.exe"], "wave", "#FFB000", "#8000C0", 25),
    g("Hollow Knight", &["hollow_knight.exe"], "breathe", "#4080FF", "#000000", 20),
    g("Hollow Knight: Silksong", &["hollow knight silksong.exe"], "fade", "#FF1030", "#FFC0A0", 25),
    g("Horizon Forbidden West", &["horizonforbiddenwest.exe"], "wave", "#FF4000", "#00C8FF", 30),
    g("League of Legends", &["league of legends.exe"], "wave", "#FFB840", "#0080C0", 30),
    g("Left 4 Dead 2", &["left4dead2.exe"], "heartbeat", "#30C000", "#000000", 35),
    g("Lethal Company", &["lethal company.exe"], "breathe", "#FF4000", "#000000", 20),
    g("Lies of P", &["lop-win64-shipping.exe"], "fade", "#0050FF", "#FFB040", 20),
    g("Marathon", &["marathon.exe"], "wipe", "#C0FF00", "#0050FF", 45),
    g("Marvel Rivals", &["marvel-win64-shipping.exe"], "wave", "#FFD000", "#FF0030", 45),
    g("Marvel's Spider-Man", &["spider-man.exe", "milesmorales.exe", "spider-man2.exe"], "wave", "#FF0000", "#0030FF", 40),
    g("Minecraft", &["minecraft.windows.exe"], "gradient", "#30C000", "#FF9040", 50),
    g("Monster Hunter Wilds", &["monsterhunterwilds.exe"], "fade", "#FFA000", "#00B060", 25),
    g("Monster Hunter: World", &["monsterhunterworld.exe"], "fade", "#00C080", "#FFB000", 25),
    g("Mortal Kombat 1", &["mk12.exe"], "wave", "#FFB000", "#FF1000", 35),
    g("Ninja Gaiden 4", &["ninjagaiden4-steam.exe"], "wave", "#FF0020", "#8A2BFF", 50),
    g("No Man's Sky", &["nms.exe"], "wave", "#FF3060", "#00C8FF", 30),
    g("Overwatch 2", &["overwatch.exe"], "gradient", "#FF9000", "#FFFFFF", 50),
    g("Palworld", &["palworld-win64-shipping.exe", "palworld-wingdk-shipping.exe"], "wave", "#00B0FF", "#60E000", 30),
    g("Path of Exile", &["pathofexile.exe", "pathofexilesteam.exe", "pathofexile_x64.exe", "pathofexile_x64steam.exe"], "fire", "#FF4000", "#FFA000", 30),
    g("Phasmophobia", &["phasmophobia.exe"], "breathe", "#6060FF", "#000000", 20),
    g("Portal 2", &["portal2.exe"], "gradient", "#0080FF", "#FF7000", 50),
    g("PUBG", &["tslgame.exe"], "fade", "#FFB000", "#FF5000", 25),
    g("Rainbow Six Siege", &["rainbowsix.exe", "rainbowsix_vulkan.exe", "rainbowsixgame.exe"], "wipe", "#0070FF", "#FF7000", 35),
    g("Red Dead Redemption 2", &["rdr2.exe"], "fade", "#FF1000", "#FF7000", 20),
    g("Resident Evil 4", &["re4.exe"], "heartbeat", "#C01000", "#000000", 30),
    g("Resident Evil Village", &["re8.exe"], "heartbeat", "#FFB060", "#000000", 25),
    g("RoboCop: Rogue City", &["robocop-win64-shipping.exe"], "scanner", "#FF0000", "#000000", 40),
    g("Rocket League", &["rocketleague.exe"], "chase", "#0080FF", "#FF8000", 60),
    g("Rust", &["rustclient.exe"], "fade", "#FF3010", "#FF8040", 25),
    g("Satisfactory", &["factorygamesteam-win64-shipping.exe", "factorygameegs-win64-shipping.exe", "factorygame-win64-shipping.exe"], "chase", "#FF8000", "#0060FF", 35),
    g("Sea of Thieves", &["sotgame.exe", "seaofthieves.exe"], "ocean", "#00C8A0", "#0060FF", 40),
    g("Sekiro", &["sekiro.exe"], "fade", "#FF4000", "#FFC080", 20),
    g("Skyrim", &["skyrimse.exe", "tesv.exe"], "aurora", "#00FFC8", "#0060FF", 35),
    g("Sonic Generations", &["sonicgenerations.exe"], "chase", "#0040FF", "#FFD000", 80),
    g("Star Citizen", &["starcitizen.exe"], "fade", "#00A0FF", "#FFFFFF", 25),
    g("Stardew Valley", &["stardew valley.exe"], "fade", "#40C000", "#FFC040", 20),
    g("Starfield", &["starfield.exe"], "gradient", "#FF2000", "#0050FF", 50),
    g("Stellar Blade", &["sb-win64-shipping.exe"], "wave", "#00C8FF", "#FF2060", 35),
    g("Street Fighter 6", &["streetfighter6.exe"], "wave", "#FF00A0", "#FFE000", 50),
    g("Subnautica", &["subnautica.exe", "subnauticazero.exe"], "ocean", "#0060FF", "#00FFC8", 35),
    g("Surviving Mars", &["marssteam.exe"], "fade", "#FF4000", "#00A0FF", 20),
    g("Tekken 8", &["polaris-win64-shipping.exe"], "wave", "#0060FF", "#FF0040", 45),
    g("Terraria", &["terraria.exe"], "wave", "#20C000", "#0080FF", 30),
    g("The Elder Scrolls Online", &["eso64.exe", "eso.exe"], "fade", "#FFC060", "#A03000", 20),
    g("The Sims 4", &["ts4_x64.exe", "ts4_dx9_x64.exe", "ts4.exe"], "breathe", "#30FF30", "#FFFFFF", 20),
    g("The Witcher 3", &["witcher3.exe"], "breathe", "#FF1000", "#000000", 20),
    g("Torchlight II", &["torchlight2.exe"], "wave", "#FF8000", "#00C8FF", 35),
    g("Valheim", &["valheim.exe"], "fade", "#0060A0", "#FF8000", 20),
    g("Valorant", &["valorant-win64-shipping.exe"], "wipe", "#FF2040", "#00FFD0", 35),
    g("Warframe", &["warframe.x64.exe", "warframe.exe"], "wave", "#00C8FF", "#FFC040", 35),
    g("Warhammer 40,000: Darktide", &["darktide.exe"], "fade", "#20A000", "#FF8000", 25),
    g("Warhammer 40,000: Space Marine 2", &["warhammer 40000 space marine 2 - retail.exe"], "gradient", "#0040FF", "#FFB000", 50),
    g("Warhammer: Vermintide 2", &["vermintide2_dx12.exe", "vermintide2.exe"], "fade", "#30C000", "#FF5000", 30),
    g("World of Warcraft", &["wow.exe", "wow-64.exe", "wowclassic.exe"], "wave", "#FFB000", "#0050FF", 25),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rgb::effects::{EFFECTS, parse_color};

    #[test]
    fn every_look_can_be_shown() {
        for (name, l) in KNOWN.iter().map(|k| (k.name, k.look())).chain(MOODS.iter().map(|m| (m.1, look(m.2)))) {
            assert!(EFFECTS.contains(&l.fx.as_str()) && parse_color(&l.c1).is_some() && parse_color(&l.c2).is_some() && (1..=100).contains(&l.speed), "{name}");
        }
    }

    #[test]
    fn every_exe_belongs_to_one_game() {
        let mut seen = std::collections::BTreeSet::new();
        for k in KNOWN {
            for e in k.exes {
                assert_eq!(super::super::game::clean(e), *e, "{}", k.name);
                assert!(seen.insert(*e), "{e}");
                assert_eq!(of(e).unwrap().name, k.name);
            }
        }
        assert!(of("notepad.exe").is_none());
    }
}
