"""Makes the drawings the tests read, with ezdxf (pip install ezdxf), a library that has nothing in
common with crabsim's reader: python3 make.py [folder]. The hall is the one of the layout round's
mockup, 72 x 48 m, with something of every kind crabsim draws."""

import sys
from pathlib import Path

import ezdxf
from ezdxf.enums import TextEntityAlignment
from ezdxf.math import Vec2

HERE = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).parent


def hall(version, units=4, at=(0, 0)):
    doc = ezdxf.new(version, setup=True)
    if units is not None:
        doc.header["$INSUNITS"] = units
    doc.header["$LTSCALE"] = 1000 if version != "R12" else 1000
    for name, colour, line_type in [
        ("Walls", 7, "CONTINUOUS"),
        ("Grid", 1, "DASHDOT"),
        ("Pillars", 4, "CONTINUOUS"),
        ("Aisles", 2, "CONTINUOUS"),
        ("Doors", 3, "CONTINUOUS"),
        ("Rooms", 6, "CONTINUOUS"),
        ("Dimensions", 140, "CONTINUOUS"),
        ("Medien Überkopf", 30, "DASHED"),
        ("Alt", 8, "CONTINUOUS"),
    ]:
        doc.layers.add(name, color=colour, linetype=line_type)
    doc.layers.get("Alt").off()
    x, y = at
    ms = doc.modelspace()
    on = lambda layer, **more: {"layer": layer, **more}
    p = lambda a, b: (a + x, b + y)
    wide = {"const_width": 300} if version != "R12" else {}
    walls = [p(-150, -150), p(72150, -150), p(72150, 48150), p(-150, 48150)]
    if version == "R12":
        ms.add_polyline2d(walls, close=True, dxfattribs=on("Walls", default_start_width=300, default_end_width=300))
    else:
        ms.add_lwpolyline(walls, close=True, dxfattribs=on("Walls", **wide))
    # The grid, with its numbers in circles.
    for i in range(7):
        ms.add_line(p(i * 12000, -2000), p(i * 12000, 50000), dxfattribs=on("Grid"))
        ms.add_circle(p(i * 12000, 51200), 1200, dxfattribs=on("Grid"))
        ms.add_text(str(i + 1), height=1000, dxfattribs=on("Grid")).set_placement(p(i * 12000, 51200), align=TextEntityAlignment.MIDDLE_CENTER)
    for i in range(5):
        ms.add_line(p(-2000, i * 12000), p(74000, i * 12000), dxfattribs=on("Grid"))
    # Pillars: a block on layer 0, filled, so it takes the layer and colour of what inserts it.
    pillar = doc.blocks.new("PILLAR")
    pillar.add_solid([(-250, -250), (250, -250), (-250, 250), (250, 250)])
    if version == "R12":
        for i in range(1, 6):
            for j in range(1, 4):
                ms.add_blockref("PILLAR", p(i * 12000, j * 12000), dxfattribs=on("Pillars"))
    else:
        ms.add_blockref("PILLAR", p(12000, 12000), dxfattribs=on("Pillars", column_count=5, column_spacing=12000, row_count=3, row_spacing=12000))
    # Doors, the second one mirrored.
    door = doc.blocks.new("DOOR", base_point=(0, 0))
    door.add_line((0, 0), (0, -4000))
    door.add_arc((0, 0), 4000, 270, 360)
    ms.add_blockref("DOOR", p(16000, 48000), dxfattribs=on("Doors"))
    ms.add_blockref("DOOR", p(56000, 48000), dxfattribs=on("Doors", xscale=-1))
    ms.add_text("GATE 1", height=900, dxfattribs=on("Doors")).set_placement(p(21000, 45500))
    ms.add_text("GATE 2", height=900, dxfattribs=on("Doors")).set_placement(p(46000, 45500))
    ms.add_text("M\u00fcllraum %%c500", height=700, rotation=90, dxfattribs=on("Rooms")).set_placement(p(71000, 20000))
    ms.add_line(p(1000, 20000), p(1000, 30000), dxfattribs=on("Alt"))
    ms.add_line(p(0, 18000), p(72000, 18000), dxfattribs=on("Medien \u00dcberkopf"))
    if version == "R12":
        return doc
    # The aisle: hatched, its edge and its name.
    edge = [p(0, 30000), p(72000, 30000), p(72000, 34000), p(0, 34000)]
    hatch = ms.add_hatch(dxfattribs=on("Aisles"))
    hatch.set_pattern_fill("ANSI31", scale=300, color=256)
    hatch.paths.add_polyline_path(edge, is_closed=True, flags=1)
    hatch.paths.add_polyline_path([p(6000, 31200), p(15500, 31200), p(15500, 32800), p(6000, 32800)], is_closed=True, flags=16)
    ms.add_lwpolyline(edge, close=True, dxfattribs=on("Aisles"))
    ms.add_text("AISLE 4.0 m", height=1200, dxfattribs=on("Aisles")).set_placement(p(6200, 31400))
    # Rooms: a rounded one, texts of several lines, a filled ring and a slot in edges.
    ms.add_lwpolyline([(*p(3000, 37000), 0), (*p(16000, 37000), 0.41421), (*p(17000, 38000), 0), (*p(17000, 43500), 0), (*p(3000, 43500), 0)], format="xyb", close=True, dxfattribs=on("Rooms"))
    ms.add_mtext("STORE\\P{\\H0.5x;\\C3;racks and\\~bins, 120 places}", dxfattribs=on("Rooms", insert=p(10000, 40250), char_height=1200, attachment_point=5, width=12000))
    ring = ms.add_hatch(dxfattribs=on("Rooms"))
    ring.set_solid_fill(rgb=(255, 102, 204))
    for radius, flags in [(1500, 1), (800, 16)]:
        ring.paths.add_edge_path(flags=flags).add_arc(p(33000, 40000), radius, 0, 360)
    slot = ms.add_hatch(dxfattribs=on("Rooms"))
    slot.set_solid_fill(color=5)
    path = slot.paths.add_edge_path()
    path.add_line(p(38000, 39000), p(42000, 39000))
    path.add_arc(p(42000, 40000), 1000, 270, 90, ccw=True)
    path.add_line(p(42000, 41000), p(38000, 41000))
    path.add_ellipse(p(38000, 40000), (0, 1000), 0.5, 0, 180, ccw=True)
    ms.add_ellipse(p(50000, 40000), major_axis=(3000, 1000), ratio=0.4, dxfattribs=on("Rooms"))
    ms.add_spline(dxfattribs=on("Medien \u00dcberkopf")).control_points = [(*p(2000, 20000), 0), (*p(10000, 28000), 0), (*p(20000, 14000), 0), (*p(30000, 27000), 0), (*p(40000, 20000), 0)]
    spline = ms.query("SPLINE").first
    spline.dxf.degree = 3
    spline.knots = [0, 0, 0, 0, 1, 2, 2, 2, 2]
    # A dimension, with the block that shows it.
    ms.add_linear_dim(base=p(0, -4000), p1=p(0, 0), p2=p(72000, 0), dimstyle="EZDXF", override={"dimtxt": 1200, "dimasz": 1000, "dimlfac": 1, "dimscale": 1}, dxfattribs=on("Dimensions")).render()
    ms.add_leader([p(60000, 5000), p(63000, 8000), p(66000, 8000)], dxfattribs=on("Dimensions"))
    ms.add_point(p(100, 100), dxfattribs=on("Walls"))
    # On paper, not in the hall.
    doc.layout("Layout1").add_line((0, 0), (1e6, 1e6))
    return doc


if __name__ == "__main__":
    hall("R12").saveas(HERE / "hall_r12.dxf")
    hall("R2000").saveas(HERE / "hall_r2000.dxf")
    hall("R2018").saveas(HERE / "hall_r2018.dxf")
    hall("R2010").saveas(HERE / "hall_binary.dxf", fmt="bin")
    hall("R2010", units=0, at=(3_456_000_000, 5_512_000_000)).saveas(HERE / "site_plan_without_unit.dxf")
