use serde_json::{json, Value};
use stimma_drawthings::{catalog, generation, proto::MetadataOverride};

fn metadata() -> MetadataOverride {
    let base: Value = serde_json::from_str(include_str!("../data/curated_models.json")).unwrap();
    let addons: Value = serde_json::from_str(include_str!("../data/addons.json")).unwrap();
    // Every curated checkpoint counts as downloaded so all tools are offered.
    let mut models = base["models"].clone();
    for model in models.as_array_mut().unwrap() {
        model["stp_installed"] = json!(true);
    }
    MetadataOverride {
        models: serde_json::to_vec(&models).unwrap(),
        loras: serde_json::to_vec(&addons["loras"]).unwrap(),
        control_nets: serde_json::to_vec(&addons["control_nets"]).unwrap(),
        upscalers: serde_json::to_vec(&addons["upscalers"]).unwrap(),
        ..Default::default()
    }
}
#[test]
fn all_named_tools_have_valid_defaults_and_pack_configuration() {
    let meta = metadata();
    let descriptors = catalog::descriptors(&meta);
    let tools = descriptors["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 28);
    for t in tools {
        let id = t["id"].as_str().unwrap();
        assert!(!id.starts_with("native-"));
        let required = t["parameter_schema"]["required"].as_array().unwrap();
        let unique: std::collections::HashSet<_> = required.iter().collect();
        assert_eq!(
            unique.len(),
            required.len(),
            "{id} repeats a required field"
        );
        let schema = &t["parameter_schema"];
        let image_generation = t["task_types"].as_array().unwrap().iter().any(|task| {
            [
                "text-to-image",
                "image-to-image",
                "inpaint-image",
                "outpaint-image",
            ]
            .iter()
            .any(|kind| task == kind)
        });
        let width = &schema["properties"]["width"];
        assert_eq!(width["maximum"], json!(4096.0));
        assert_eq!(width["x-step"], json!(64));
        assert_eq!(width["x-paired-with"], json!("height"));
        if image_generation {
            assert_eq!(
                width["x-resolution-slider-max-pixels"],
                json!(4194304),
                "{id}"
            );
            for (w, h) in [(3136, 1344), (4096, 2048)] {
                catalog::validate(width, &json!(w), "width").unwrap();
                catalog::validate(&schema["properties"]["height"], &json!(h), "height").unwrap();
            }
        } else {
            assert!(
                width.get("x-resolution-slider-max-pixels").is_none(),
                "{id}"
            );
        }
        for (name, field) in schema["properties"].as_object().unwrap() {
            if let Some(default) = field.get("default") {
                // Required source images deliberately have no usable empty default.
                if name != "input_images" || field["minItems"] == 0 {
                    catalog::validate(field, default, name).unwrap_or_else(|e| panic!("{id}: {e}"));
                }
            }
        }
        let mut input = json!({});
        if schema["properties"].get("prompt").is_some() {
            input["prompt"] = json!("schema fixture");
        }
        if schema["required"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "input_images")
        {
            input["input_images"] = json!(["source.png"]);
        }
        if schema["properties"].get("mask").is_some() {
            input["mask"] = json!("mask.png");
        }
        let (profile, _, params) = catalog::prepare(id, &input, &meta).unwrap();
        generation::configuration(&profile, &params, input.get("input_images").is_some())
            .unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    // Tools without a downloaded checkpoint are flagged for hosts that ask,
    // hidden from others, and never executable.
    let mut missing = metadata();
    let mut models: Vec<Value> = serde_json::from_slice(&missing.models).unwrap();
    for model in &mut models {
        if model["file"] == "z_image_turbo_1.0_q8p.ckpt" {
            model["stp_installed"] = json!(false);
        }
    }
    missing.models = serde_json::to_vec(&models).unwrap();
    let hidden = catalog::descriptors(&missing);
    assert_eq!(hidden["tools"].as_array().unwrap().len(), 27);
    assert!(!hidden["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["id"] == "z-image-turbo"));
    let flagged = catalog::descriptors_for(&missing, true);
    let z = flagged["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == "z-image-turbo")
        .unwrap();
    assert_eq!(z["status"], "needs_setup");
    assert!(catalog::prepare("z-image-turbo", &json!({"prompt":"test"}), &missing).is_err());
    // Ready tools only offer downloaded checkpoints.
    let ready = descriptors["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == "z-image-turbo")
        .unwrap();
    assert_eq!(
        ready["parameter_schema"]["properties"]["checkpoint"]["enum"],
        json!(["z_image_turbo_1.0_q8p.ckpt"])
    );
    for old in [
        "native-image",
        "native-image-inpaint",
        "native-image-outpaint",
        "native-video",
    ] {
        assert!(catalog::prepare(old, &json!({"prompt":"test"}), &meta).is_err());
    }
}
#[test]
fn model_specific_guidance_inputs_and_expert_pair_survive_wire() {
    let meta = metadata();
    let (profile, _, params) = catalog::prepare(
        "flux1-dev",
        &json!({"prompt":"test", "guidance_embed":4.5}),
        &meta,
    )
    .unwrap();
    let (wire, _) = generation::configuration(&profile, &params, false).unwrap();
    use stimma_drawthings::generated::stimma_drawthings::_generated::config::root_as_generation_configuration as decode;
    let config = decode(&wire).unwrap();
    assert_eq!(config.guidance_scale(), 1.0);
    assert_eq!(config.guidance_embed(), 4.5);
    assert!(catalog::prepare("flux1-dev", &json!({"prompt":"test", "guidance":4}), &meta).is_err());
    for id in [
        "qwen-edit-2509",
        "qwen-edit-2511",
        "wan22-i2v",
        "ltx-2.3-i2v",
        "seedvr2-3b",
    ] {
        assert!(
            catalog::prepare(id, &json!({"prompt":"test"}), &meta).is_err(),
            "{id}"
        );
        assert!(catalog::prepare(id, &json!({"prompt":"test", "input_images":[]}), &meta).is_err());
    }
    let (profile, _, params) =
        catalog::prepare("wan22-t2v", &json!({"prompt":"test"}), &meta).unwrap();
    let (wire, _) = generation::configuration(&profile, &params, false).unwrap();
    let config = decode(&wire).unwrap();
    assert_eq!(config.num_frames(), 81);
    assert_eq!(
        config.refiner_model(),
        Some("wan_v2.2_a14b_lne_t2v_q8p.ckpt")
    );
    assert_eq!(config.refiner_start(), 0.5);
    let (profile, _, params) =
        catalog::prepare("seedvr2-3b", &json!({"input_images":["source.png"]}), &meta).unwrap();
    let (wire, _) = generation::configuration(&profile, &params, true).unwrap();
    assert_eq!(decode(&wire).unwrap().num_frames(), 1);
    assert_eq!(decode(&wire).unwrap().steps(), 1);
}
#[test]
fn lora_and_control_choices_are_family_specific() {
    let mut meta = metadata();
    meta.loras = serde_json::to_vec(&json!([
        {"file":"sdxl-lora.ckpt","version":"sdxl_base_v0.9"},
        {"file":"flux-lora.ckpt","version":"flux1"}
    ]))
    .unwrap();
    let tools = catalog::descriptors(&meta);
    for t in tools["tools"].as_array().unwrap() {
        let props = &t["parameter_schema"]["properties"];
        assert!(props["native_configuration"]["properties"]
            .get("num_frames")
            .is_none());
        if t["id"] == "sdxl" {
            assert_eq!(
                props["loras"]["items"]["properties"]["path"]["enum"],
                json!(["sdxl-lora.ckpt"])
            );
        }
        if t["id"] == "flux1-dev" {
            assert_eq!(
                props["loras"]["items"]["properties"]["path"]["enum"],
                json!(["flux-lora.ckpt"])
            );
        }
        if t["id"] == "wan22-t2v" {
            assert!(props.get("generate_audio").is_none());
        }
        if t["id"] == "seedvr2-3b" {
            assert!(props.get("loras").is_none());
        }
    }
}

#[test]
fn embedded_models_and_expert_dependencies_have_pinned_checksums() {
    let base: Value = serde_json::from_str(include_str!("../data/curated_models.json")).unwrap();
    for model in base["models"].as_array().unwrap() {
        for file in stimma_drawthings::store::dependencies(model).unwrap() {
            let hash = base["sha256"][&file]
                .as_str()
                .unwrap_or_else(|| panic!("Missing checksum: {file}"));
            assert_eq!(hash.len(), 64, "{file}");
        }
    }
}
#[test]
fn outpaint_tools_satisfy_stimma_outpaint_image_contract() {
    // Mirrors Stimma's TASK_SCHEMA_REQUIREMENTS["outpaint-image"]: a tool that
    // declares the task must expose these inputs, or the host rejects it.
    let required_input = [
        "input_images",
        "expand_top_pct",
        "expand_bottom_pct",
        "expand_left_pct",
        "expand_right_pct",
    ];
    let meta = metadata();
    let descriptors = catalog::descriptors(&meta);
    let outpaint: Vec<_> = descriptors["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| {
            t["task_types"]
                .as_array()
                .unwrap()
                .contains(&json!("outpaint-image"))
        })
        .collect();
    let ids: Vec<_> = outpaint.iter().map(|t| t["id"].as_str().unwrap()).collect();
    assert!(ids.contains(&"flux2-klein-9b-outpaint"), "{ids:?}");
    assert!(ids.contains(&"sdxl-outpaint"), "{ids:?}");
    for t in outpaint {
        let id = t["id"].as_str().unwrap();
        let props = t["parameter_schema"]["properties"].as_object().unwrap();
        for field in required_input {
            assert!(props.contains_key(field), "{id} lacks {field}");
        }
        assert!(t["output_schema"]["properties"].get("assets").is_some());
        for field in catalog::OUTPAINT_EXPAND_FIELDS {
            let s = &props[field];
            assert_eq!(s["default"], json!(0), "{id} {field}");
            assert_eq!(s["minimum"], json!(0.0), "{id} {field}");
            assert_eq!(s["maximum"], json!(100.0), "{id} {field}");
            assert_eq!(s["x-format"], json!("percent"), "{id} {field}");
            catalog::validate(s, &json!(25), field).unwrap();
            // Shown with the prompt, not tucked under Advanced.
            assert!(t["layout"][0]["params"]
                .as_array()
                .unwrap()
                .contains(&json!({"name": field})));
        }
        assert!(!props.keys().any(|k| k.starts_with("outpaint_")), "{id}");
        let params =
            json!({"prompt":"test","input_images":["a"],"expand_left_pct":25,"expand_top_pct":10});
        catalog::prepare(id, &params, &meta).unwrap();
    }
}
#[test]
fn outpaint_plan_returns_the_exact_frame_the_host_expects() {
    use generation::outpaint_plan;
    // 10% right of 1024x1024: the host expects 1126x1024, not a 64-aligned 1152.
    let p = json!({"expand_right_pct":10});
    let plan = outpaint_plan(&p, 1024, 1024, 1024, 1024).unwrap();
    assert_eq!((plan.frame_width, plan.frame_height), (1126, 1024));
    assert_eq!((plan.left, plan.top), (0, 0));
    assert_eq!((plan.gen_width % 64, plan.gen_height % 64), (0, 0));
    // Geometry comes from the source, not the tool's 1024x1024 size inputs.
    let p = json!({"expand_right_pct":25});
    let plan = outpaint_plan(&p, 1536, 768, 1024, 1024).unwrap();
    assert_eq!((plan.frame_width, plan.frame_height), (1920, 768));
    // Truncation matches the app: 7% of 333 is 23.31 -> 23.
    let p = json!({"expand_left_pct":7,"expand_top_pct":50,"expand_bottom_pct":1});
    let plan = outpaint_plan(&p, 333, 250, 1024, 1024).unwrap();
    assert_eq!(
        (plan.frame_width, plan.frame_height, plan.left, plan.top),
        (356, 377, 23, 125)
    );
    assert!(plan.gen_width <= 4096 && plan.gen_height <= 4096);
    // A thin margin survives rounding to a small 64-aligned canvas.
    let thin = outpaint_plan(&json!({"expand_top_pct":1}), 1200, 150, 256, 256).unwrap();
    assert_eq!((thin.gen_width, thin.gen_height), (704, 64));
    let (_, mask) = thin.canvas(&image::RgbaImage::new(1200, 150));
    assert!((0..8).all(|y| mask.get_pixel(300, y).0 == [255]));
    assert_eq!(mask.get_pixel(300, 8).0, [0]);
    assert_eq!(mask.get_pixel(300, 63).0, [0]);
    // Transparency in the source survives the paste back.
    let clear = image::RgbaImage::new(1200, 150);
    let gen = image::RgbaImage::from_pixel(704, 64, image::Rgba([0, 0, 255, 255]));
    let mut png = std::io::Cursor::new(vec![]);
    gen.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let out = image::load_from_memory(&thin.finish(&png.into_inner(), &clear).unwrap())
        .unwrap()
        .to_rgba8();
    assert_eq!(out.dimensions(), (1200, 151));
    assert_eq!(out.get_pixel(600, 0).0[3], 255);
    assert_eq!(out.get_pixel(600, 1).0, [0, 0, 0, 0]);
    // Seams line up: a canvas painted by region (top margin red, source rows
    // green, right margin blue) maps back region for region, even when a thin
    // margin was padded to 8 pixels on the canvas.
    let p = json!({"expand_top_pct":1,"expand_right_pct":50});
    let seam = outpaint_plan(&p, 1200, 150, 256, 256).unwrap();
    let (_, mask) = seam.canvas(&image::RgbaImage::new(1200, 150));
    let (gw, gh) = (seam.gen_width, seam.gen_height);
    let top_rows = (0..gh)
        .take_while(|&y| mask.get_pixel(0, y).0 == [255])
        .count() as u32;
    let src_cols = (0..gw)
        .take_while(|&x| mask.get_pixel(x, gh - 1).0 == [0])
        .count() as u32;
    assert_eq!(top_rows, 8);
    let painted = image::RgbaImage::from_fn(gw, gh, |x, y| {
        if y < top_rows {
            image::Rgba([255, 0, 0, 255])
        } else if x < src_cols {
            image::Rgba([0, 255, 0, 255])
        } else {
            image::Rgba([0, 0, 255, 255])
        }
    });
    let mut png = std::io::Cursor::new(vec![]);
    painted.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let clear = image::RgbaImage::new(1200, 150);
    let out = image::load_from_memory(&seam.finish(&png.into_inner(), &clear).unwrap())
        .unwrap()
        .to_rgba8();
    assert_eq!((seam.left, seam.top), (0, 1));
    assert_eq!(out.dimensions(), (1800, 151));
    assert_eq!(out.get_pixel(1500, 0).0, [255, 0, 0, 255]);
    for y in [1, 2, 80, 150] {
        assert_eq!(out.get_pixel(1200, y).0, [0, 0, 255, 255], "row {y}");
    }
    assert_eq!(out.get_pixel(1199, 1).0, [0, 0, 0, 0]);
    // An expansion too small to add a pixel is not an outpaint.
    assert!(outpaint_plan(&json!({"expand_left_pct":1}), 50, 50, 1024, 1024).is_err());
    assert!(outpaint_plan(&json!({}), 1024, 768, 1024, 1024).is_err());

    // The finished image is the frame, with the source restored at its offset.
    let source = image::RgbaImage::from_pixel(333, 250, image::Rgba([200, 10, 10, 255]));
    let (canvas, mask) = plan.canvas(&source);
    assert_eq!(canvas.dimensions(), (plan.gen_width, plan.gen_height));
    assert_eq!(mask.dimensions(), canvas.dimensions());
    assert_eq!(mask.get_pixel(0, 0).0, [255]);
    let generated =
        image::RgbImage::from_pixel(plan.gen_width, plan.gen_height, image::Rgb([0, 0, 255]));
    let mut png = std::io::Cursor::new(vec![]);
    generated
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let out = plan.finish(&png.into_inner(), &source).unwrap();
    let out = image::load_from_memory(&out).unwrap().to_rgb8();
    assert_eq!(out.dimensions(), (356, 377));
    assert_eq!(out.get_pixel(23, 125).0, [200, 10, 10]);
    assert_eq!(out.get_pixel(355, 374).0, [200, 10, 10]);
    assert_eq!(out.get_pixel(0, 0).0, [0, 0, 255]);
    assert_eq!(out.get_pixel(355, 375).0, [0, 0, 255]);
    assert_eq!(out.get_pixel(22, 125).0, [0, 0, 255]);
}
