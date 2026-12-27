use super::*;
use crate::{
    content::Feature,
    testing::{test_content, test_mods},
};

/// Content with a tree `test:mine` of the fixture's logs and leaves, shaped
/// by script `shape`, whose text is `script`, beside those in `others`.
fn content(script: &str, others: &[(&str, &str)]) -> Content {
    let mut files = vec![
        (
            "features/mine.json5",
            r#"{ type: "tree", log: { block: "fixture:log", properties: { wood: "fixture:birch" } },
                 leaves: { block: "fixture:leaves" }, forms: [{ script: "shape" }] }"#,
        ),
        ("scripts/shape.luau", script),
    ];
    files.extend(others);
    test_content(&files)
}

fn script(content: &Content) -> &ShapeScript {
    let Some(Feature::Tree(tree)) = content.feature("test:mine") else {
        panic!("no tree");
    };
    match &tree.forms[0].shape {
        TreeShape::Script(script) => script,
        shape => panic!("{shape:?}"),
    }
}

/// Where the parts of the tree `script` shapes from `seed` are.
fn shaped(script: &str, seed: u64) -> Result<ShapedTree, String> {
    let content = content(script, &[]);
    (super::tests::script(&content).run(IVec3::new(5, 60, -5), seed)).map_err(|e| e.to_string())
}

fn fails(script: &str) -> String {
    shaped(script, 1).unwrap_err()
}

#[test]
fn a_script_says_where_logs_and_leaves_go() {
    let content = content(
        r#"
        function on_shape(tree)
            assert(tree.id == "test:mine")
            assert(tree.pos == vector.create(5, 60, -5))
            -- Leaves never take a log's place, whichever comes first.
            tree:leaves(vector.create(0, 1, 0))
            tree:log(vector.zero)
            tree:log(vector.create(0, 1, 0))
            tree:leaves(vector.zero)
            tree:log(vector.create(-1.5, 1.9, 0), { axis = "x" })
            tree:leaves(vector.create(-2, 4, 0))
        end
        "#,
        &[],
    );
    let shaped = script(&content).shape(IVec3::new(5, 60, -5), 1).unwrap();
    let log = |axis| {
        let block = content.block("fixture:log").unwrap();
        let state = block.state(&[("wood", "fixture:birch"), ("axis", axis)]);
        (state.unwrap(), true)
    };
    let leaves = (content.default_state("fixture:leaves").unwrap(), false);
    let expected = [
        (IVec3::ZERO, log("y")),
        (IVec3::new(-2, 1, 0), log("x")),
        (IVec3::new(0, 1, 0), log("y")),
        (IVec3::new(-2, 4, 0), leaves),
    ];
    let expected = expected.map(|(at, (state, log))| (at, state, log));
    assert_eq!(shaped.turned, [expected]);
    let limbs = Limbs {
        height: 2,
        reach: 2,
        hold: 4,
    };
    assert_eq!(shaped.limbs, limbs);
}

/// A tree comes from its place and random numbers alone: not from what ran
/// before it, in the script or on the thread.
#[test]
fn nothing_carries_over_between_trees() {
    let content = content(
        r#"
        local module = require("module")
        count = (count or 0) + 1
        local trees = 0
        function on_shape(tree)
            trees += 1
            module.trees += 1
            assert(count == 1 and trees == 1 and module.trees == 1, "something carried over")
            for y = 0, math.random(3, 60) do
                tree:log(vector.create(0, y, 0))
                tree:leaves(vector.create(math.random(-8, 8), y, math.random(-8, 8)))
            end
        end
        "#,
        &[("scripts/module.luau", "return { trees = 0 }")],
    );
    let script = script(&content);
    let roots = |i: i32| IVec3::new(i * 9, 40, -i);
    let forwards: Vec<_> = (0..40)
        .map(|i| script.run(roots(i), i as u64 % 7).unwrap())
        .collect();
    // On several threads at once, in other orders, none kept.
    std::thread::scope(|scope| {
        for step in [1, 3, 7, 39] {
            let forwards = &forwards;
            scope.spawn(move || {
                for n in 0..40 {
                    let i = (n * step + step) % 40;
                    let again = script.run(roots(i), i as u64 % 7).unwrap();
                    assert!(again == forwards[i as usize], "tree {i} differs");
                }
            });
        }
    });
    // Different numbers, different trees; the same, the same.
    assert!(forwards[0] != forwards[1]);
    assert!(forwards[0] == forwards[7]);
    let files = shape_files(&content);
    assert_eq!(
        files.into_iter().collect::<Vec<_>>(),
        [
            "test-mods/fixture/scripts/crooked_oak.luau",
            "test-mods/test/scripts/module.luau",
            "test-mods/test/scripts/shape.luau"
        ]
    );
}

/// A state's first tree is no different from its later ones: Luau may
/// share a function made again and again where it was loaded, but not
/// elsewhere.
#[test]
fn functions_are_as_new_in_the_first_tree_as_the_next() {
    let content = content(
        r#"
        function on_shape(tree)
            local seen, height = {}, 0
            for _ = 1, 4 do
                local made = function() end
                if not seen[made] then
                    seen[made] = true
                    height += 1
                end
            end
            for y = 0, height - 1 do
                tree:log(vector.create(0, y, 0))
            end
        end
        "#,
        &[],
    );
    let script = script(&content);
    let first = script.run(IVec3::ZERO, 1).unwrap();
    assert_eq!(first, script.run(IVec3::ZERO, 1).unwrap());
    assert_eq!(script.check(), None);
}

/// What it requires for some trees only is still one of its files, and
/// they're known before any tree has grown.
#[test]
fn a_scripts_files_are_known_before_it_shapes_a_tree() {
    let content = content(
        "function on_shape(tree) if tree.pos.x > 0 then require('late') end \
         tree:log(vector.zero) end",
        &[("scripts/late.luau", "return (")],
    );
    // Even one that doesn't load, or mending it wouldn't be noticed.
    assert!(shape_files(&content).contains("test-mods/test/scripts/late.luau"));
}

#[test]
fn what_differs_between_runs_isnt_there() {
    for name in [
        "world",
        "net",
        "side",
        "commands",
        "storage",
        "pcall",
        "xpcall",
        "newproxy",
        "os",
        "coroutine",
        "string",
        "getfenv",
        "collectgarbage",
        "gcinfo",
        "print",
    ] {
        let script = format!(
            "function on_shape(tree) assert({name} == nil, 'there') tree:log(vector.zero) end"
        );
        shaped(&script, 1).unwrap_or_else(|error| panic!("{name}: {error}"));
    }
    shaped(
        "function on_shape(tree) assert(tostring({}) == 'table' and tostring(2) == '2') \
         assert(tostring(tree) == 'userdata' and tostring(on_shape) == 'function') \
         assert(`{ {} } {tree} {2.5}` == 'table userdata 2.5') tree:log(vector.zero) end",
        1,
    )
    .unwrap();
}

#[test]
fn a_tree_that_cant_be_is_an_error() {
    let error = fails("function on_shape(tree) tree:leaves(vector.zero) end");
    assert!(error.contains("no log at its root"), "{error}");
    let error = fails("function on_shape(tree)\ntree:log(vector.create(0, 3, 9)) end");
    assert!(
        error.contains("shape.luau:2: (0, 3, 9) is out of"),
        "{error}"
    );
    let error = fails("function on_shape(tree) tree:log(vector.create(0, -1, 0)) end");
    assert!(error.contains("out of a tree's reach"), "{error}");
    let error = fails("function on_shape(tree) tree:log(vector.zero, { axis = 'w' }) end");
    assert!(error.contains("can't be `w`"), "{error}");
    // The tallest there may be, and one more.
    let tall = "function on_shape(tree) for y = 0, TOP do tree:log(vector.create(0, y, 0)) end end";
    let height = shaped(&tall.replace("TOP", "63"), 1).unwrap().limbs.height;
    assert_eq!(height, MAX_TRUNK);
    let error = fails(&tall.replace("TOP", "64"));
    assert!(error.contains("0 to 63 up"), "{error}");
    let error = fails("function on_shap(tree) end");
    assert!(error.contains("it has no `on_shape`"), "{error}");
    let error = fails("function on_shape(tree");
    assert!(error.contains("shape.luau:1"), "{error}");
    // It isn't there at all, which the content says.
    let missing = r#"{ type: "tree", log: { block: "fixture:log" },
        leaves: { block: "fixture:leaves" }, forms: [{ script: "gone" }] }"#;
    let content = Content::from_mods(test_mods(&[("features/mine.json5", missing)]));
    let errors = content.errors.join("\n");
    assert!(errors.contains("there's no script `test:gone`"), "{errors}");
}

/// A script can't hold up the land it's making: loops, big tables and
/// strings all run out, with the same answer every time.
#[test]
fn a_script_runs_out_of_steps_and_memory() {
    let looping = "function on_shape(tree) while true do end end";
    let error = fails(looping);
    assert!(
        error.contains("ran past its budget of 50000 steps"),
        "{error}"
    );
    for (script, message) in [
        (
            "function on_shape(tree) local s = 'x' while true do s = s .. s end end",
            "memory cap",
        ),
        (
            "function on_shape(tree) local t = table.create(100000, 1) \
             while true do table.find(t, 2) end end",
            "budget",
        ),
        (
            "function on_shape(tree) table.create(100000000) end",
            "budget",
        ),
        (
            "function on_shape(tree) local s = '1' for _ = 1, 18 do s ..= s end \
             while true do tonumber(s, 16) end end",
            "budget",
        ),
        (
            "function on_shape(tree) while true do select('#', unpack({}, 1, 5000)) end end",
            "budget",
        ),
        (
            "function on_shape(tree) table.move({}, 1, '400000', 1) end",
            "argument 3 of `table.move` is a string, not a number",
        ),
        (
            "function on_shape(tree) table.find({}, 1, 2) end",
            "takes only a table and a value",
        ),
    ] {
        let start = std::time::Instant::now();
        let error = fails(script);
        assert!(error.contains(message), "{script}: {error}");
        // Generous, for a busy machine: it's milliseconds.
        assert!(start.elapsed() < Duration::from_secs(20), "{script}");
    }
    // Close to the limit, whatever ran before, it's the same.
    let content = content(
        "function on_shape(tree) local s = {} for i = 1, tree.pos.x do s[i] = { i, i } end \
         tree:log(vector.zero) end",
        &[],
    );
    let script = script(&content);
    let fits = |i: i32| script.run(IVec3::new(i, 0, 0), 0).is_ok();
    let first: Vec<bool> = (0..50).map(|i| fits(i * 1000)).collect();
    let again: Vec<bool> = (0..50).rev().map(|i| fits(i * 1000)).collect();
    assert!(first.iter().eq(again.iter().rev()), "{first:?} {again:?}");
    assert!(first[0] && !first[49]);
    // And one that takes much and gives it back before it's done.
    let content = self::content(
        "function on_shape(tree) local t = table.create(tree.pos.x) t[1000000] = 1 \
         tree:log(vector.zero) end",
        &[],
    );
    let script = self::script(&content);
    for n in (90_000..135_000).step_by(500) {
        let fits = |script: &ShapeScript| script.run(IVec3::new(n, 0, 0), 0).is_ok();
        // Whether or not there's a state to use again.
        script.run(IVec3::ZERO, 0).unwrap();
        let reused = fits(script);
        locked(&script.idle).clear();
        assert_eq!(reused, fits(script), "{n}");
    }
}

/// A script that fails leaves its tree out, everywhere it would reach.
#[test]
fn a_failing_tree_doesnt_grow() {
    let content = content(
        "function on_shape(tree) assert(tree.pos.x > 0, 'too far west') tree:log(vector.zero) end",
        &[],
    );
    let script = script(&content);
    for _ in 0..2 {
        assert_eq!(script.shape(IVec3::NEG_ONE, 3), None);
        assert!(script.shape(IVec3::ONE, 3).is_some());
    }
    let errors = shape_errors(&content);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("too far west"), "{errors:?}");
}

/// The one thing that can still differ, tables ordered by address, is
/// what the check is for.
#[test]
fn the_check_finds_trees_that_differ() {
    let content = content(
        r#"
        function on_shape(tree)
            tree:log(vector.zero)
            local ends = {}
            for i = 1, 8 do
                ends[{}] = i
            end
            local y = 1
            for _, i in ends do
                tree:leaves(vector.create(i, y, 0))
                y += 1
            end
        end
        "#,
        &[],
    );
    let errors = shape_errors(&content);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("shapes different trees"), "{errors:?}");
}

/// Sorting costs a step for each time two entries are compared, as they may
/// be long text: these have no time limit to stop it.
#[test]
fn sorting_long_text_runs_out_of_steps() {
    let error = fails(
        r#"
        function on_shape(tree)
            local text = "a"
            for _ = 1, 12 do text ..= text end
            local list, other = table.create(4096, text .. "a"), text .. "b"
            for i = 1, 4096, 2 do list[i] = other end
            table.sort(list)
            table.sort(list)
        end
        "#,
    );
    assert!(
        error.contains("ran past its budget of 50000 steps"),
        "{error}"
    );
}
