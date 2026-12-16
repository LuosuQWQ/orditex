//! 标签拖拽排序的**纯逻辑**验收（不启 GUI）。
//!
//! 拖拽本身（指针跟手、竖线、松手不误触切换、动画观感）要真窗口才能验，在手工清单里；
//! 这里钉住三块最容易错、又最难在真机上看出来的东西：
//! 1. `reorder` 的排列计算 + 越界夹取；
//! 2. C17 的几何：跟手夹取（`clamp_drag_left`）、边缘自动滚动（`edge_scroll`）、
//!    位次解析（`squeeze_slot` / `gap_at_x`）——拖动中每条标签到底该在哪一格；
//! 3. C17 的动画：逐帧插值（`step_toward`）必须**有限帧内收敛**，
//!    松手落位后位置与静止位次**逐位相等**（差一个亚像素都算抖动尾巴）。

use orditex_gui::ui::tabs::{
    clamp_drag_left, drag_targets, edge_scroll, gap_at_x, gap_changes_order, gap_to_target, permute,
    reorder, rest_targets, slot_x, squeeze_slot, step_toward, ANIM_EPS, ANIM_TAU,
};

// 几何基准：第一个槽位从 100 起，标签宽 120、缝 2 → 槽位 100/222/344/466/588…
const FL: f32 = 100.0;
const TW: f32 = 120.0;
const GP: f32 = 2.0;
/// 60fps 的一帧
const DT: f32 = 1.0 / 60.0;

// ================================================================= reorder

#[test]
fn reorder_identity_when_same_slot() {
    assert_eq!(reorder(5, 2, 2), vec![0, 1, 2, 3, 4]);
    assert_eq!(reorder(1, 0, 0), vec![0]);
    assert_eq!(reorder(0, 0, 0), Vec::<usize>::new());
}

#[test]
fn reorder_move_backward() {
    // 第 4 个拖到最前：0,1,2,3,4 -> 4,0,1,2,3
    assert_eq!(reorder(5, 4, 0), vec![4, 0, 1, 2, 3]);
    // 第 3 个前移一位：0,1,2,3,4 -> 0,1,3,2,4
    assert_eq!(reorder(5, 3, 2), vec![0, 1, 3, 2, 4]);
}

#[test]
fn reorder_move_forward() {
    // 第 0 个拖到最后：0,1,2,3,4 -> 1,2,3,4,0
    assert_eq!(reorder(5, 0, 4), vec![1, 2, 3, 4, 0]);
    // 第 1 个后移一位：0,1,2,3,4 -> 0,2,1,3,4
    assert_eq!(reorder(5, 1, 2), vec![0, 2, 1, 3, 4]);
}

#[test]
fn reorder_clamps_out_of_range() {
    // 越界不 panic，夹到两端
    assert_eq!(reorder(3, 99, 0), vec![2, 0, 1]);
    assert_eq!(reorder(3, 0, 99), vec![1, 2, 0]);
    assert_eq!(reorder(3, 99, 99), vec![0, 1, 2]);
    // 空列表怎么拖都不炸
    assert!(reorder(0, 7, 9).is_empty());
}

#[test]
fn reorder_is_always_a_permutation() {
    for len in 1..=6 {
        for from in 0..len {
            for to in 0..len {
                let mut order = reorder(len, from, to);
                let mut sorted = order.clone();
                sorted.sort_unstable();
                assert_eq!(sorted, (0..len).collect::<Vec<_>>(), "len={len} from={from} to={to}");
                // from 恰好落在 to 上（说明真移过去了）
                assert_eq!(order.iter().position(|&v| v == from), Some(to));
                order.clear();
            }
        }
    }
}

// ============================================== C17 几何：跟手夹取与边缘滚动

#[test]
fn clamp_keeps_tab_inside_strip() {
    // 可用范围 0..800、标签宽 120、两端各留 6 → 左界 6，右界 800-6-120=674
    assert_eq!(clamp_drag_left(0.0, 800.0, TW, -999.0, 6.0), 6.0);
    assert_eq!(clamp_drag_left(0.0, 800.0, TW, 9999.0, 6.0), 674.0);
    // 范围内原样跟手（不夹就不该有任何吸附感）
    assert_eq!(clamp_drag_left(0.0, 800.0, TW, 300.0, 6.0), 300.0);
    // 夹取之后整块标签仍然在条里：左不越界、右不吃进 `+` 的位
    for want in [-500.0_f32, -1.0, 0.0, 1.0, 300.0, 673.0, 674.0, 900.0] {
        let x = clamp_drag_left(0.0, 800.0, TW, want, 6.0);
        assert!(x >= 6.0 && x + TW <= 800.0 - 6.0, "want={want} got={x}");
    }
}

#[test]
fn clamp_survives_strip_narrower_than_tab() {
    // 条比"标签 + 两边余量"还窄：下限赢，不能算出 hi < lo 然后被 clamp 反向夹爆
    assert_eq!(clamp_drag_left(0.0, 60.0, TW, 500.0, 6.0), 6.0);
    assert_eq!(clamp_drag_left(0.0, 60.0, TW, -500.0, 6.0), 6.0);
    // 余量为 0 时贴着条边
    assert_eq!(clamp_drag_left(0.0, 800.0, TW, -99.0, 0.0), 0.0);
}

#[test]
fn edge_scroll_zero_in_middle_and_capped_at_edges() {
    // 条 0..800，边缘带 28，满速 5
    assert_eq!(edge_scroll(400.0, 0.0, 800.0, 28.0, 5.0), 0.0);
    assert_eq!(edge_scroll(0.0, 0.0, 800.0, 28.0, 5.0), -5.0);
    assert_eq!(edge_scroll(800.0, 0.0, 800.0, 28.0, 5.0), 5.0);
    // 拖出条外也还是满速（不会越拖越快）
    assert_eq!(edge_scroll(-500.0, 0.0, 800.0, 28.0, 5.0), -5.0);
    assert_eq!(edge_scroll(5000.0, 0.0, 800.0, 28.0, 5.0), 5.0);
    // 带内是线性的：正中带边 = 半速
    assert_eq!(edge_scroll(14.0, 0.0, 800.0, 28.0, 5.0), -2.5);
    assert_eq!(edge_scroll(786.0, 0.0, 800.0, 28.0, 5.0), 2.5);
    // 中间整段（含带外的正常区域）一律 0，且速度永远不超过 max_step
    for px in (0..=800).step_by(7) {
        let v = edge_scroll(px as f32, 0.0, 800.0, 28.0, 5.0);
        assert!(v.abs() <= 5.0, "px={px} v={v}");
        if (28.0..=772.0).contains(&(px as f32)) {
            assert_eq!(v, 0.0, "px={px} 不该滚");
        }
    }
    // 带为 0 → 永不滚（避免除零变成 NaN 一路传给 tab_scroll）
    assert_eq!(edge_scroll(0.0, 0.0, 800.0, 0.0, 5.0), 0.0);
}

// ==================================================== C17 位次解析（挤让）

#[test]
fn squeeze_slot_identity_around_own_place() {
    // 缝落在自己左右两道 = 原地：谁都不用动
    for hole in [2, 3] {
        assert!(!gap_changes_order(2, hole), "hole={hole} 不该算换位");
        for i in 0..5 {
            let got = squeeze_slot(5, 2, hole, i);
            if i == 2 {
                assert_eq!(got, None, "被拖的那个跟手走，不占槽");
            } else {
                assert_eq!(got, Some(i), "hole={hole} i={i} 原地不该挪");
            }
        }
    }
}

#[test]
fn squeeze_slot_moves_backward() {
    // 第 4 个拖到最前：0/1/2/3 各让出一格
    assert_eq!(squeeze_slot(5, 4, 0, 0), Some(1));
    assert_eq!(squeeze_slot(5, 4, 0, 1), Some(2));
    assert_eq!(squeeze_slot(5, 4, 0, 2), Some(3));
    assert_eq!(squeeze_slot(5, 4, 0, 3), Some(4));
    assert_eq!(squeeze_slot(5, 4, 0, 4), None);
}

#[test]
fn squeeze_slot_moves_forward() {
    // 第 0 个拖到最后（缝 5 = 最右）：1/2/3/4 各往回缩一格
    assert_eq!(squeeze_slot(5, 0, 5, 1), Some(0));
    assert_eq!(squeeze_slot(5, 0, 5, 2), Some(1));
    assert_eq!(squeeze_slot(5, 0, 5, 3), Some(2));
    assert_eq!(squeeze_slot(5, 0, 5, 4), Some(3));
    assert_eq!(squeeze_slot(5, 0, 5, 0), None);
}

#[test]
fn squeeze_slot_leaves_exactly_one_hole() {
    // 任意 n/from/gap：被拖的那个空出来，别人恰好填满剩下的 n-1 格
    for n in 1..=6 {
        for from in 0..n {
            for hole in 0..=n {
                let mut slots: Vec<usize> = Vec::new();
                let mut holes = 0;
                for i in 0..n {
                    match squeeze_slot(n, from, hole, i) {
                        Some(s) => slots.push(s),
                        None => holes += 1,
                    }
                }
                assert_eq!(holes, 1, "n={n} from={from} hole={hole} 应该有且只有一个空位");
                slots.sort_unstable();
                let hole_slot = gap_to_target(from, hole, n);
                let want: Vec<usize> = (0..n).filter(|&s| s != hole_slot).collect();
                assert_eq!(slots, want, "n={n} from={from} hole={hole}");
            }
        }
    }
}

#[test]
fn drag_targets_drag_left_is_clamped_follow() {
    // 被拖的就在 drag_left（已经夹过），别人的目标一律落在槽位栅格上
    let targets = drag_targets(FL, TW, GP, 4, 1, 3, 250.0);
    assert_eq!(targets.len(), 4);
    assert_eq!(targets[1], 250.0);
    for (i, &x) in targets.iter().enumerate() {
        if i == 1 {
            continue;
        }
        assert_eq!(x, slot_x(FL, TW, GP, squeeze_slot(4, 1, 3, i).unwrap()));
        // 栅格判定：(x - FL) 必须是 (TW + GP) 的整数倍
        let k = (x - FL) / (TW + GP);
        assert!((k - k.round()).abs() < 1e-4, "i={i} x={x} 不在槽位上");
    }
}

#[test]
fn drag_targets_open_a_hole_at_the_gap() {
    // 第 3 个拖到最前：槽位 0 空出来，0/1/2 各右移一格
    let targets = drag_targets(FL, TW, GP, 4, 3, 0, FL);
    assert_eq!(targets, vec![222.0, 344.0, 466.0, FL]);
    // 原地（缝落在原处）：除了被拖的那个，其余全在自己的槽上
    let targets = drag_targets(FL, TW, GP, 4, 1, 2, FL + 122.0);
    assert_eq!(targets, rest_targets(FL, TW, GP, 4));
}

#[test]
fn gap_index_is_global_when_scrolled() {
    // 滚到只看得见 3/4/5 号：缝位次必须是全局下标，不能退回可视序号 0/1/2
    let spans = [(3usize, 160.0_f32), (4, 282.0), (5, 404.0)];
    assert_eq!(gap_at_x(&spans, 8, 100.0), 3); // 在第一个可见标签左边 → 它左缝
    assert_eq!(gap_at_x(&spans, 8, 200.0), 4);
    assert_eq!(gap_at_x(&spans, 8, 500.0), 6); // 在所有可见标签右边 → 最后一个右缝
    // 一个都看不见（或没有标签）也别 panic
    assert_eq!(gap_at_x(&[], 0, 50.0), 0);
    assert_eq!(gap_at_x(&[], 5, 50.0), 5);
}

#[test]
fn gap_changes_order_only_off_own_place() {
    for from in 0..5 {
        for hole in 0..=6 {
            let want = hole != from && hole != from + 1;
            assert_eq!(gap_changes_order(from, hole), want, "from={from} hole={hole}");
        }
    }
}

#[test]
fn gap_to_target_matches_reorder() {
    // 缝位次 → move_tab 的下标：能换位时，reorder 的结果必须把 from 送到 to
    for len in 1..=6 {
        for from in 0..len {
            for hole in 0..=len {
                let to = gap_to_target(from, hole, len);
                assert!(to < len.max(1), "len={len} from={from} hole={hole} to={to} 越界");
                let order = reorder(len, from, to);
                if gap_changes_order(from, hole) {
                    assert_eq!(order.iter().position(|&v| v == from), Some(to));
                    assert_ne!(order, (0..len).collect::<Vec<_>>(), "该换位的却没换");
                } else {
                    assert_eq!(order, (0..len).collect::<Vec<_>>(), "原地却动了");
                }
            }
        }
    }
    // 空列表不炸
    assert_eq!(gap_to_target(0, 3, 0), 0);
}

// ============================================================== C17 每帧动画

#[test]
fn step_toward_converges_and_stops() {
    let targets = [122.0, 244.0];
    let mut xs = [0.0, 0.0];
    let mut frames = 0;
    let mut moving = true;
    while moving {
        let (nx, m) = step_toward(&xs, &targets, DT, ANIM_TAU);
        // 单调逼近，不许冲过头（指数逼近不会过冲，过冲就是公式写错了）
        for j in 0..2 {
            assert!(nx[j] >= xs[j] && nx[j] <= targets[j], "frame={frames} j={j}");
        }
        xs = [nx[0], nx[1]];
        moving = m;
        frames += 1;
        assert!(frames < 200, "200 帧还没收敛，request_repaint 会一直亮着");
    }
    // 不是一步到位，也不是永不落地
    assert!(frames > 2, "两帧就走完说明根本没插值");
    assert_eq!(xs, targets, "收敛后必须逐位等于目标（差一点就是抖动尾巴）");

    // 收敛之后一直静默：位置不变，也永远不再喊"还在动"
    for _ in 0..100 {
        let (nx, m) = step_toward(&xs, &targets, DT, ANIM_TAU);
        assert!(!m, "收敛后又开始动了");
        assert_eq!(nx, targets.to_vec());
    }
}

#[test]
fn step_toward_snaps_inside_epsilon() {
    // 差得比死区还小 → 直接吸附，不产生"永远动不完"的亚像素尾巴
    let (xs, moving) = step_toward(&[100.1], &[100.0], DT, ANIM_TAU);
    assert_eq!(xs, vec![100.0]);
    assert!(!moving);
    // 死区外还在动，但一步就到死区里
    let start = 100.0 + ANIM_EPS * 2.0;
    let (xs, moving) = step_toward(&[start], &[100.0], DT, ANIM_TAU);
    assert!(moving);
    assert!(xs[0] < start && xs[0] >= 100.0);
}

#[test]
fn step_toward_zero_dt_is_a_no_op() {
    // 首帧/时钟没走：位置不许动，但也不能谎称"已经静止"
    let (xs, moving) = step_toward(&[0.0, 50.0], &[100.0, 50.0], 0.0, ANIM_TAU);
    assert_eq!(xs, vec![0.0, 50.0]);
    assert!(moving);
    // 已经停在目标上就不动、也不算动
    let (xs, moving) = step_toward(&[100.0], &[100.0], 0.0, ANIM_TAU);
    assert_eq!(xs, vec![100.0]);
    assert!(!moving);
    // 长度对不上（刚开/关过标签）：不插值，直接落位
    let (xs, moving) = step_toward(&[1.0, 2.0, 3.0], &[10.0], DT, ANIM_TAU);
    assert_eq!(xs, vec![10.0]);
    assert!(!moving);
}

#[test]
fn permute_keeps_each_tab_position() {
    // reorder(4, 0, 2) = [1,2,0,3]：新 0 号拿旧 1 号的位置，依此类推
    assert_eq!(reorder(4, 0, 2), vec![1, 2, 0, 3]);
    assert_eq!(permute(&[10.0, 20.0, 30.0, 40.0], &reorder(4, 0, 2)), vec![20.0, 30.0, 10.0, 40.0]);
    // 恒等排列原样返回
    assert_eq!(permute(&[7.0, 8.0], &[0, 1]), vec![7.0, 8.0]);
    // 长度对不上（不该发生，但别 panic）
    assert_eq!(permute(&[1.0, 2.0, 3.0], &[0, 1]), vec![1.0, 2.0, 3.0]);
}

#[test]
fn drop_settles_to_rest_without_jitter() {
    // 端到端（纯逻辑版）：按住 → 挤让收敛 → 松手搬位置 → 再收敛到静止位次
    for len in 2..=5 {
        for from in 0..len {
            for hole in 0..=len {
                let rest = rest_targets(FL, TW, GP, len);
                // 被拖的那个原地不动（drag_left = 它自己的槽），别人按位次让位
                let mid = drag_targets(FL, TW, GP, len, from, hole, rest[from]);
                assert_eq!(mid[from], rest[from], "被拖的跟手位置不该被挤让动画带走");

                // 一：拖动中，其余标签逐帧挪到挤让位次
                let xs = settle(&rest, &mid, "拖动中");
                for (i, &x) in xs.iter().enumerate() {
                    assert_eq!(x, mid[i], "len={len} from={from} hole={hole} i={i} 挤让没落位");
                }

                // 二：松手 → 按 reorder 搬一遍位置，再朝静止位次收敛
                if gap_changes_order(from, hole) {
                    let to = gap_to_target(from, hole, len);
                    let moved = permute(&xs, &reorder(len, from, to));
                    // 搬过之后每条标签还是从自己刚才的位置出发（不是从别人的位置起飞）
                    for (k, &old) in reorder(len, from, to).iter().enumerate() {
                        assert_eq!(moved[k], xs[old], "k={k} 位置没跟着标签走");
                    }
                    let landed = settle(&moved, &rest, "松手后");
                    assert_eq!(landed, rest, "len={len} from={from} hole={hole} 落位后有残差");
                }
            }
        }
    }
}

/// 反复插值直到不再动（模拟按住不放的若干帧），返回最终位置。
/// 超过上限还没停 = 动画不收敛，真机上就是"松手以后一直在抖"。
fn settle(from: &[f32], to: &[f32], stage: &str) -> Vec<f32> {
    let mut xs = from.to_vec();
    let mut frames = 0;
    loop {
        let (nx, moving) = step_toward(&xs, to, DT, ANIM_TAU);
        xs = nx;
        frames += 1;
        if !moving {
            return xs;
        }
        assert!(frames < 200, "{stage}：200 帧还没收敛（位置 {xs:?} 目标 {to:?}）");
    }
}
#[test]
fn release_frame_keeps_absolute_positions() {
    // 松手那一帧：目标位次**仍按拖动中的快照**算，走一帧之后再按 reorder 搬下标
    // （见 draw 里的 `held`）。反过来先退回静止位次再搬，刚让开的标签会先朝旧槽位
    // 抽一下、再被搬回去，松手瞬间有个几像素的回头抖。这条钉的是"搬完以后没人回头"。
    for len in 2..=5 {
        for from in 0..len {
            for hole in 0..=len {
                if !gap_changes_order(from, hole) {
                    continue;
                }
                let rest = rest_targets(FL, TW, GP, len);
                // 指针停在缝那一侧的槽上：离自己的槽位可能隔好几格
                let drag_left = slot_x(FL, TW, GP, hole.min(len - 1));
                let mid = drag_targets(FL, TW, GP, len, from, hole, drag_left);
                let squeezed = settle(&rest, &mid, "拖动中");

                // 一：松手这一帧，目标还是拖动中的位次
                let (frame, _) = step_toward(&squeezed, &mid, DT, ANIM_TAU);
                // 二：按同一个 reorder 搬下标（顺序与 draw 里一致）
                let to = gap_to_target(from, hole, len);
                let mut cur = permute(&frame, &reorder(len, from, to));

                // 三：之后每条标签只朝自己的落点单向走，全程不许回抽
                let mut frames = 0;
                loop {
                    let before: Vec<f32> = cur.iter().zip(&rest).map(|(c, r)| (c - r).abs()).collect();
                    let (nx, moving) = step_toward(&cur, &rest, DT, ANIM_TAU);
                    for (k, (&c, &r)) in nx.iter().zip(&rest).enumerate() {
                        let after = (c - r).abs();
                        assert!(
                            after <= before[k] + 1e-3,
                            "len={len} from={from} hole={hole} k={k} 回抽了 {}px",
                            after - before[k]
                        );
                    }
                    cur = nx;
                    frames += 1;
                    if !moving {
                        break;
                    }
                    assert!(frames < 200, "len={len} from={from} hole={hole} 落位不收敛");
                }
                assert_eq!(cur, rest, "len={len} from={from} hole={hole} 没落到静止位次");
            }
        }
    }
}
