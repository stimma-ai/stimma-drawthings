Outpaint tools now take Stimma's `outpaint-image` inputs: `expand_top_pct`, `expand_bottom_pct`, `expand_left_pct` and `expand_right_pct`, each a percent of the source's matching axis. Stimma no longer rejects `flux2-klein-9b-outpaint` and `sdxl-outpaint` at load.

The result is exactly the source grown by those percentages, with the source's own pixels, transparency included, left in place. Width and height set the pixel budget the canvas is generated at.

Inpaint and outpaint schemas no longer list `input_images` twice in `required`, which strict JSON Schema hosts rejected.
