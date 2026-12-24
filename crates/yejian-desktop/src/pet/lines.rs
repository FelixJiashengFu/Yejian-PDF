//! Bilingual voice lines from MolAstria's pet-core.js.
use super::*;

pub(super) fn line(s: &Pet, seed: usize) -> &'static str {
    let mood = s.mood();
    if seed.is_multiple_of(2) || matches!(mood, Mood::Hungry | Mood::Tired | Mood::Sleeping) {
        let pair = match mood {
            Mood::Sleeping => [tr("呼……呼……", "Zzz…"), tr("（睡得正香）", "(fast asleep)")],
            Mood::Hungry => [
                tr("肚子咕咕叫了。", "My tummy is rumbling."),
                tr("想吃一块苯环饼干。", "A benzene cookie would be nice."),
            ],
            Mood::Tired => [
                tr("有点困了……", "Getting a bit sleepy…"),
                tr("可以让我睡一会儿吗？", "Could I take a nap?"),
            ],
            Mood::Sad => [
                tr(
                    "好久没人陪我玩了。",
                    "Nobody has played with me for a while.",
                ),
                tr("摸摸我好不好？", "Pat me, please?"),
            ],
            Mood::Happy => [
                tr("今天也一起做研究吧！", "Let’s do some research today!"),
                tr("你来啦！", "You’re here!"),
            ],
            Mood::Ok => [
                tr("今天想学点什么？", "What shall we learn today?"),
                tr("我在这儿陪着你。", "I’m right here with you."),
            ],
        };
        return pair[(seed / 2) % 2];
    }
    let common = [
        tr(
            "一摩尔大约是 6.022×10²³ 个粒子。",
            "A mole is about 6.022×10²³ particles.",
        ),
        tr(
            "氢原子基态的能量是 −13.6 eV。",
            "The hydrogen atom’s ground state sits at −13.6 eV.",
        ),
        tr(
            "水分子的键角大约是 104.5°。",
            "Water’s bond angle is about 104.5°.",
        ),
        tr(
            "C₆₀ 有 12 个五边形和 20 个六边形，像一只足球。",
            "C₆₀ has 12 pentagons and 20 hexagons, like a football.",
        ),
        tr(
            "金是黄色的，和相对论效应有关：6s 轨道收缩了。",
            "Gold looks yellow because of relativity: its 6s orbital contracts.",
        ),
        tr(
            "密度泛函理论的主角是电子密度，不是波函数。",
            "In density functional theory the star is the electron density, not the wavefunction.",
        ),
        tr(
            "Hartree–Fock 让每个电子只感受其他电子的平均场。",
            "Hartree–Fock lets each electron feel only the average field of the others.",
        ),
        tr("液氮在 −196 °C 沸腾。", "Liquid nitrogen boils at −196 °C."),
        tr(
            "1 Hartree 大约是 27.2 eV。",
            "One hartree is about 27.2 eV.",
        ),
        tr(
            "苯的六个 C–C 键一样长，大约 1.39 Å。",
            "All six C–C bonds in benzene are the same length, about 1.39 Å.",
        ),
        tr(
            "电子的自旋是 ½，所以一个轨道最多住两个电子。",
            "Electrons have spin ½, so one orbital holds at most two of them.",
        ),
    ];
    let i = (seed / 2) % (common.len() + 2);
    if let Some(fact) = common.get(i) {
        return fact;
    }
    let personal = if s.kind == Kind::Astra {
        [
            tr(
                "我身上的六边形和苯环一样有六条边。",
                "My hexagon has six sides, just like a benzene ring.",
            ),
            tr(
                "我的轨道上有一颗小行星，转一圈要好一会儿。",
                "A little planet rides my orbit; one lap takes a while.",
            ),
        ]
    } else {
        [
            tr(
                "牵牛花清早开花，英文叫 morning glory。",
                "Morning glories open early in the day, hence the name.",
            ),
            tr(
                "我是一朵还没开的牵牛花。",
                "I am a morning glory that has not opened yet.",
            ),
        ]
    };
    personal[i - common.len()]
}
pub(super) fn why(reason: Refusal) -> &'static str {
    match reason {
        Refusal::Asleep => tr(
            "它睡着了，先让它睡一会儿。",
            "It’s asleep. Let it rest for a bit.",
        ),
        Refusal::Full => tr(
            "吃不下了，过几个小时再喂吧。",
            "Too full. Try again in a few hours.",
        ),
        Refusal::Tired => tr("太累了，先让它睡一觉。", "Too tired. Let it sleep first."),
        Refusal::Hungry => tr(
            "饿得玩不动，先喂点东西。",
            "Too hungry to play. Feed it first.",
        ),
        Refusal::Awake => tr("它本来就醒着。", "It’s already awake."),
        Refusal::Poor => tr(
            "露珠还不够，多读几页就有了。",
            "Not enough dew yet. A few more pages will do.",
        ),
    }
}
