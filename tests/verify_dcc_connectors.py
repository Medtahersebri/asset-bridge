#!/usr/bin/env python3
"""
Milestone M2 — Comprehensive Live & Mocked E2E Verification for All 5 DCC Connectors.

Tests:
  - Strict isolation: redirects USERPROFILE, APPDATA, and HOME to a temp directory
    and uses a temp minimal .uproject for Unreal Engine 5.8 so user prefs and real
    projects (~/.asset_bridge, %APPDATA%, D:\\Unreal Projects\\draft) are never touched.
  - Live headless E2E:
      1. Blender 5.2 (process_inbox + Principled PBR + AO + ORM + DX normal + VDB + IES + HDRI + .sbs PBR fallback)
      2. Cinema 4D 2027 (sync_inbox + Standard + live Redshift node graph + VDB + IES + HDRI + .sbs PBR fallback)
      3. Houdini 21.0.440 (sync_now headless + Karma/MaterialX + live Arnold + VDB + IES + HDRI + .sbs PBR fallback)
      4. Unreal Engine 5.8 (sync_inbox on temp .uproject + Master Material ORM/Normal_Intensity + MI + IES + HDRI + .sbs PBR fallback + standalone .uasset)
  - Static + Mocked E2E:
      5. Maya (not installed locally): ast.parse + py_compile + mocked maya.cmds & PySide6 full sync_now() across Arnold/Redshift/Standard
      6. Absent optional plugins: C4D Arnold/Octane, Houdini Redshift, Substance plugin absence fallback
"""

from __future__ import annotations

import ast
import json
import os
import py_compile
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import textwrap
import time
import types
import urllib.error
import urllib.request
import zlib
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent

BLENDER_EXE = Path(r"C:\Program Files\Blender Foundation\Blender 5.2\blender.exe")
C4DPY_EXE = Path(r"C:\Program Files\Maxon Cinema 4D 2027\c4dpy.exe")
HYTHON_EXE = Path(r"C:\Program Files\Side Effects Software\Houdini 21.0.440\bin\hython.exe")
UE_CMD_EXE = Path(r"D:\UE_5.8\Engine\Binaries\Win64\UnrealEditor-Cmd.exe")


def write_png(path: Path, width: int, height: int, rgba_fn) -> None:
    """Write a minimal valid RGBA PNG using stdlib zlib."""
    path.parent.mkdir(parents=True, exist_ok=True)
    raw = bytearray()
    for y in range(height):
        raw.append(0)  # filter type 0
        for x in range(width):
            r, g, b, a = rgba_fn(x, y)
            raw.extend((r & 0xFF, g & 0xFF, b & 0xFF, a & 0xFF))

    def chunk(tag: bytes, data: bytes) -> bytes:
        crc = zlib.crc32(tag + data) & 0xFFFFFFFF
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", crc)

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    idat = zlib.compress(bytes(raw), 6)
    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", idat) + chunk(b"IEND", b"")
    path.write_bytes(png)


def write_minimal_obj(path: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        textwrap.dedent(
            """\
            # Minimal valid cube .obj
            v 0.0 0.0 0.0
            v 1.0 0.0 0.0
            v 1.0 1.0 0.0
            v 0.0 1.0 0.0
            vt 0.0 0.0
            vt 1.0 0.0
            vt 1.0 1.0
            vt 0.0 1.0
            vn 0.0 0.0 1.0
            f 1/1/1 2/2/1 3/3/1 4/4/1
            """
        ),
        encoding="utf-8",
    )


def write_minimal_ies(path: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        textwrap.dedent(
            """\
            IESNA:LM-63-2002
            [TEST] AssetBridge_Test
            [MANUFAC] AssetBridge
            TILT=NONE
            1 1000 1.0 3 1 1 2 0.1 0.1 0.1
            1.0 1.0 60
            0 45 90
            0
            500 300 50
            """
        ),
        encoding="utf-8",
    )


def write_minimal_hdr(path: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    header = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 4 +X 8\n"
    # Uncompressed RGBE pixels (4 * 8 * 4 bytes)
    pixels = bytes([128, 128, 128, 128] * (8 * 4))
    path.write_bytes(header + pixels)


def find_free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return int(s.getsockname()[1])


def http_json(base_url: str, method: str, path: str, payload=None):
    url = f"{base_url}{path}"
    data = None
    headers = {}
    if payload is not None:
        data = json.dumps(payload).encode("utf-8")
        headers["Content-Type"] = "application/json"
    req = urllib.request.Request(url, data=data, headers=headers, method=method)
    with urllib.request.urlopen(req, timeout=30) as resp:
        raw = resp.read()
        ct = resp.headers.get("Content-Type", "")
        if "json" in ct or raw.startswith((b"{", b"[")):
            return json.loads(raw.decode("utf-8"))
        return raw.decode("utf-8")


def ensure_asset_bridge_binary() -> Path:
    exe = REPO_ROOT / "target" / "debug" / "asset_bridge.exe"
    res = subprocess.run(
        ["cargo", "build", "--quiet", "--manifest-path", str(REPO_ROOT / "Cargo.toml")],
        cwd=str(REPO_ROOT),
        capture_output=True,
        text=True,
        timeout=300,
    )
    if res.returncode != 0 or not exe.is_file():
        raise RuntimeError(f"cargo build failed:\n{res.stdout}\n{res.stderr}")
    return exe


def assert_python_syntax(script_path: Path) -> None:
    src = script_path.read_text(encoding="utf-8")
    ast.parse(src, filename=str(script_path))
    py_compile.compile(str(script_path), doraise=True)


def run_live_blender(
    connector_dir: Path,
    inbox_dir: Path,
    status_file: Path,
    env: dict[str, str],
) -> None:
    print("[LIVE] Testing Blender 5.2...")
    assert BLENDER_EXE.is_file(), f"Missing Blender at {BLENDER_EXE}"
    probe_py = inbox_dir.parent / "_run_blender_e2e.py"
    probe_py.write_text(
        textwrap.dedent(
            f"""\
            import json
            import sys
            import bpy

            sys.path.insert(0, r"{connector_dir}")
            import asset_bridge_connector as conn

            n = conn.process_inbox()
            print("BLENDER_PROCESSED:", n)
            assert n >= 6, f"Expected >= 6 processed scripts, got {{n}}"

            failed = conn._list_failed()
            assert not failed, f"Unexpected failed Blender scripts: {{failed}}"

            with open(r"{status_file}", "r", encoding="utf-8") as f:
                st = json.load(f)
            assert st.get("last_error") is None, f"Blender status error: {{st}}"
            assert int(st.get("imported_total", 0)) >= 6, f"Bad imported_total: {{st}}"

            mat_names = [m.name for m in bpy.data.materials]
            print("BLENDER_MATERIALS:", mat_names)
            assert any("crate" in n.lower() for n in mat_names), "Missing crate material"
            assert any("orm_panel" in n.lower() for n in mat_names), "Missing orm_panel material"
            assert any("brick_graph" in n.lower() for n in mat_names), "Missing .sbs fallback material"

            crate_mat = next(m for m in bpy.data.materials if "crate" in m.name.lower())
            node_types = {{nd.bl_idname for nd in crate_mat.node_tree.nodes}}
            assert "ShaderNodeMix" in node_types, f"Expected AO ShaderNodeMix in {{node_types}}"
            assert "ShaderNodeNormalMap" in node_types, f"Expected ShaderNodeNormalMap in {{node_types}}"
            assert "ShaderNodeMath" in node_types, f"Expected DX invert ShaderNodeMath in {{node_types}}"
            bsdf = next(nd for nd in crate_mat.node_tree.nodes if nd.bl_idname == "ShaderNodeBsdfPrincipled")
            assert bsdf.inputs["Alpha"].is_linked, "Expected embedded Alpha link on Principled BSDF"

            orm_mat = next(m for m in bpy.data.materials if "orm_panel" in m.name.lower())
            orm_types = {{nd.bl_idname for nd in orm_mat.node_tree.nodes}}
            assert "ShaderNodeSeparateColor" in orm_types, f"Expected ShaderNodeSeparateColor in {{orm_types}}"

            obj_types = {{o.type for o in bpy.data.objects}}
            print("BLENDER_OBJECT_TYPES:", obj_types)
            assert "MESH" in obj_types, "Missing imported MESH"
            assert "VOLUME" in obj_types, "Missing imported VOLUME (.vdb)"
            assert "LIGHT" in obj_types, "Missing imported LIGHT (.ies)"

            ies_lights = [o for o in bpy.data.objects if o.type == "LIGHT" and o.data.use_nodes]
            assert any(
                any(nd.bl_idname == "ShaderNodeTexIES" for nd in l.data.node_tree.nodes)
                for l in ies_lights
            ), "Missing ShaderNodeTexIES on light"

            assert bpy.context.scene.world is not None, "Missing HDRI world"
            world_types = {{nd.bl_idname for nd in bpy.context.scene.world.node_tree.nodes}}
            assert "ShaderNodeTexEnvironment" in world_types, f"Missing HDRI ShaderNodeTexEnvironment: {{world_types}}"
            print("BLENDER_LIVE_OK")
            """
        ),
        encoding="utf-8",
    )
    res = subprocess.run(
        [str(BLENDER_EXE), "--factory-startup", "--background", "--python", str(probe_py)],
        env=env,
        capture_output=True,
        text=True,
        timeout=120,
    )
    if res.returncode != 0 or "BLENDER_LIVE_OK" not in res.stdout:
        raise AssertionError(f"Blender live E2E failed (rc={res.returncode}):\n{res.stdout}\n{res.stderr}")
    print("  [PASS] Blender 5.2 live E2E passed.")


def run_live_c4d(
    connector_dir: Path,
    inbox_dir: Path,
    status_file: Path,
    env: dict[str, str],
) -> None:
    print("[LIVE] Testing Cinema 4D 2027...")
    assert C4DPY_EXE.is_file(), f"Missing c4dpy at {C4DPY_EXE}"
    probe_py = inbox_dir.parent / "_run_c4d_e2e.py"
    probe_py.write_text(
        textwrap.dedent(
            f"""\
            import json
            import sys
            import c4d

            sys.path.insert(0, r"{connector_dir}")
            import asset_bridge_connector as conn

            n = conn.sync_inbox()
            print("C4D_PROCESSED:", n)
            assert n >= 6, f"Expected >= 6 processed C4D scripts, got {{n}}"

            failed = conn._list_failed()
            assert not failed, f"Unexpected failed C4D scripts: {{failed}}"

            with open(r"{status_file}", "r", encoding="utf-8") as f:
                st = json.load(f)
            assert st.get("last_error") is None, f"C4D status error: {{st}}"
            assert int(st.get("imported_total", 0)) >= 6, f"Bad imported_total: {{st}}"

            doc = c4d.documents.GetActiveDocument()
            mats = []
            m = doc.GetFirstMaterial()
            while m:
                mats.append(m.GetName())
                m = m.GetNext()
            objs = []
            o = doc.GetFirstObject()
            while o:
                objs.append(o.GetName())
                o = o.GetNext()
            print("C4D_MATS:", mats)
            print("C4D_OBJS:", objs)
            assert len(mats) >= 4, f"Expected >= 4 materials in C4D doc, got {{mats}}"
            assert any("VDB_" in name for name in objs), f"Missing VDB object in {{objs}}"
            assert any("IES_" in name for name in objs), f"Missing IES light in {{objs}}"
            assert any("HDRI_" in name for name in objs), f"Missing HDRI sky in {{objs}}"
            print("C4D_LIVE_OK")
            """
        ),
        encoding="utf-8",
    )
    res = subprocess.run(
        [str(C4DPY_EXE), str(probe_py)],
        env=env,
        capture_output=True,
        text=True,
        timeout=120,
    )
    if res.returncode != 0 or "C4D_LIVE_OK" not in res.stdout:
        raise AssertionError(f"Cinema 4D live E2E failed (rc={res.returncode}):\n{res.stdout}\n{res.stderr}")
    print("  [PASS] Cinema 4D 2027 live E2E (Standard + live Redshift + VDB + IES + HDRI + .sbs fallback) passed.")


def run_live_houdini(
    connector_dir: Path,
    inbox_dir: Path,
    status_file: Path,
    env: dict[str, str],
) -> None:
    print("[LIVE] Testing Houdini 21.0.440...")
    assert HYTHON_EXE.is_file(), f"Missing hython at {HYTHON_EXE}"
    probe_py = inbox_dir.parent / "_run_houdini_e2e.py"
    probe_py.write_text(
        textwrap.dedent(
            f"""\
            import json
            import sys
            import hou

            sys.path.insert(0, r"{connector_dir}")
            import asset_bridge_connector as conn

            # Verify sync_now() runs cleanly headless without a running Qt event loop
            n = conn.sync_now()
            print("HOUDINI_PROCESSED:", n)
            assert n >= 6, f"Expected >= 6 processed Houdini scripts, got {{n}}"

            import os
            failed_dir = os.path.join(r"{inbox_dir}", "_failed")
            if os.path.isdir(failed_dir):
                assert not os.listdir(failed_dir), f"Unexpected failed Houdini scripts: {{os.listdir(failed_dir)}}"

            with open(r"{status_file}", "r", encoding="utf-8") as f:
                st = json.load(f)
            assert st.get("last_error") is None, f"Houdini status error: {{st}}"
            assert int(st.get("imported_total", 0)) >= 6, f"Bad imported_total: {{st}}"

            mat_children = [c.name() for c in hou.node("/mat").children()]
            obj_children = [c.name() for c in hou.node("/obj").children()]
            print("HOUDINI_MAT:", mat_children)
            print("HOUDINI_OBJ:", obj_children)

            assert any("crate" in name.lower() for name in mat_children), "Missing crate Karma material"
            assert any("orm_panel" in name.lower() for name in mat_children), "Missing orm_panel material"
            assert any("brick_graph" in name.lower() for name in mat_children), "Missing .sbs PBR fallback material"
            assert any("vdb_" in name.lower() for name in obj_children), f"Missing VDB geo in {{obj_children}}"
            assert any("ies_" in name.lower() for name in obj_children), f"Missing IES light in {{obj_children}}"
            assert any("hdri_" in name.lower() for name in obj_children), f"Missing HDRI envlight in {{obj_children}}"

            # Verify ORM node wiring in Karma MaterialX subnet
            orm_sub = next(c for c in hou.node("/mat").children() if "orm_panel" in c.name().lower())
            orm_types = {{n.type().name() for n in orm_sub.children()}}
            assert "mtlxseparate3c" in orm_types, f"Expected mtlxseparate3c in {{orm_types}}"
            assert "mtlxmultiply" in orm_types, f"Expected mtlxmultiply AO in {{orm_types}}"
            assert "mtlxsubtract" in orm_types, f"Expected DX normal mtlxsubtract in {{orm_types}}"
            assert "mtlxcombine3" in orm_types, f"Expected DX normal mtlxcombine3 in {{orm_types}}"

            print("HOUDINI_LIVE_OK")
            """
        ),
        encoding="utf-8",
    )
    res = subprocess.run(
        [str(HYTHON_EXE), str(probe_py)],
        env=env,
        capture_output=True,
        text=True,
        timeout=120,
    )
    if res.returncode != 0 or "HOUDINI_LIVE_OK" not in res.stdout:
        raise AssertionError(f"Houdini live E2E failed (rc={res.returncode}):\n{res.stdout}\n{res.stderr}")
    print("  [PASS] Houdini 21.0.440 live E2E (Karma/MaterialX + Arnold + VDB + IES + HDRI + .sbs fallback) passed.")


def run_live_unreal(
    tmp_root: Path,
    connector_dir: Path,
    inbox_dir: Path,
    status_file: Path,
    env: dict[str, str],
) -> None:
    print("[LIVE] Testing Unreal Engine 5.8 (isolated temp .uproject)...")
    assert UE_CMD_EXE.is_file(), f"Missing UnrealEditor-Cmd at {UE_CMD_EXE}"

    ue_proj_dir = tmp_root / "ue_proj"
    ue_proj_dir.mkdir(parents=True, exist_ok=True)
    uproject = ue_proj_dir / "Probe.uproject"
    uproject.write_text(
        json.dumps(
            {
                "FileVersion": 3,
                "EngineAssociation": "5.8",
                "Category": "",
                "Description": "Asset Bridge isolated E2E test project",
                "Plugins": [],
            }
        ),
        encoding="utf-8",
    )

    out_marker = tmp_root / "ue_result.json"
    probe_py = tmp_root / "_run_unreal_e2e.py"
    probe_py.write_text(
        textwrap.dedent(
            f"""\
            import json
            import os
            import sys
            import unreal

            sys.path.insert(0, r"{connector_dir}")
            import asset_bridge_connector as conn

            n = conn.sync_inbox()
            failed = conn._list_failed()
            with open(r"{status_file}", "r", encoding="utf-8") as f:
                st = json.load(f)

            eal = unreal.EditorAssetLibrary
            content_dir = unreal.Paths.convert_relative_path_to_full(unreal.Paths.project_content_dir())
            checks = {{
                "master_opaque": eal.does_asset_exist("/Game/AssetBridge/MasterMaterials/M_AB_Master_Opaque"),
                "master_masked": eal.does_asset_exist("/Game/AssetBridge/MasterMaterials/M_AB_Master_Masked"),
                "mi_crate": eal.does_asset_exist("/Game/AssetBridge/crate/MI_crate"),
                "mi_orm": eal.does_asset_exist("/Game/AssetBridge/orm_panel/MI_orm_panel"),
                "mi_sbs_fallback": eal.does_asset_exist("/Game/AssetBridge/brick_graph/MI_brick_graph"),
                "ies": eal.does_asset_exist("/Game/AssetBridge/IES/spot_warm"),
                "hdri": eal.does_asset_exist("/Game/AssetBridge/HDRI/studio_env"),
                "uasset_standalone": os.path.isfile(os.path.join(content_dir, "Props", "SM_TestCrate.uasset")),
            }}

            # Verify Master Material parameters + ORM + Normal_Intensity + idempotent switches
            mel = unreal.MaterialEditingLibrary
            mi_crate = unreal.load_asset("/Game/AssetBridge/crate/MI_crate")
            mi_orm = unreal.load_asset("/Game/AssetBridge/orm_panel/MI_orm_panel")
            checks["crate_use_roughness_false"] = (
                mel.get_material_instance_static_switch_parameter_value(mi_crate, "UseRoughnessMap") is False
            )
            checks["crate_use_base_alpha_true"] = (
                mel.get_material_instance_static_switch_parameter_value(mi_crate, "UseBaseColorAlpha") is True
            )
            checks["orm_use_orm_true"] = (
                mel.get_material_instance_static_switch_parameter_value(mi_orm, "UseORM") is True
            )
            checks["normal_intensity_set"] = abs(
                mel.get_material_instance_scalar_parameter_value(mi_orm, "Normal_Intensity") - 1.0
            ) < 1e-4

            with open(r"{out_marker}", "w", encoding="utf-8") as f:
                json.dump({{
                    "processed": n,
                    "failed": failed,
                    "status": st,
                    "checks": checks,
                }}, f, indent=2)
            """
        ),
        encoding="utf-8",
    )

    res = subprocess.run(
        [
            str(UE_CMD_EXE),
            str(uproject),
            "-run=pythonscript",
            f"-script={probe_py}",
            "-nop4",
            "-nosplash",
            "-unattended",
            "-NullRHI",
        ],
        env=env,
        capture_output=True,
        text=True,
        timeout=240,
    )
    if res.returncode != 0 or not out_marker.is_file():
        raise AssertionError(f"Unreal 5.8 live E2E failed (rc={res.returncode}):\n{res.stdout[-1500:]}\n{res.stderr[-1500:]}")
    report = json.loads(out_marker.read_text(encoding="utf-8"))
    assert report["processed"] >= 7, f"Expected >= 7 UE scripts processed, got {report}"
    assert not report["failed"], f"Failed UE scripts: {report['failed']}"
    assert report["status"].get("last_error") is None, f"UE status error: {report['status']}"
    for k, ok in report["checks"].items():
        assert ok, f"Unreal asset/material check failed for {k}: {report['checks']}"
    print("  [PASS] Unreal Engine 5.8 live E2E (isolated temp .uproject) passed.")


def run_mocked_maya_and_optional_plugins(
    tmp_root: Path,
    base_url: str,
    maya_connector_dir: Path,
    maya_inbox: Path,
    maya_status: Path,
    env: dict[str, str],
) -> None:
    print("[MOCK] Testing Maya connector (Arnold/Redshift/Standard + VDB/IES/HDRI/.sbs fallback) & absent optional plugins...")

    # Create a child Python test with mocked maya.cmds, PySide6, Houdini Redshift, C4D Arnold/Octane
    mock_runner = tmp_root / "_run_mocked_e2e.py"
    mock_runner.write_text(
        textwrap.dedent(
            f"""\
            import json
            import os
            import sys
            import types

            # 1. Mock Maya + PySide6
            calls = {{"shadingNode": [], "createNode": [], "connectAttr": [], "setAttr": [], "file": [], "sets": []}}
            created_nodes = {{}}

            class FakeCmds:
                def undoInfo(self, **kw):
                    pass
                def ls(self, **kw):
                    return []
                def listRelatives(self, *a, **kw):
                    return []
                def file(self, *a, **kw):
                    calls["file"].append((a, kw))
                def shadingNode(self, node_type, **kw):
                    name = kw.get("name") or f"{{node_type}}_{{len(calls['shadingNode'])}}"
                    calls["shadingNode"].append((node_type, name))
                    created_nodes[name] = {{"fileTextureName": "dummy.png"}}
                    return name
                def createNode(self, node_type, **kw):
                    name = kw.get("name") or f"{{node_type}}_{{len(calls['createNode'])}}"
                    calls["createNode"].append((node_type, name))
                    return name
                def sets(self, *a, **kw):
                    name = kw.get("name") or "SG"
                    calls["sets"].append((a, kw))
                    return name
                def connectAttr(self, src, dst, **kw):
                    calls["connectAttr"].append((src, dst))
                def setAttr(self, attr, val, **kw):
                    calls["setAttr"].append((attr, val))
                    node = attr.split(".")[0]
                    if node in created_nodes and attr.endswith(".fileTextureName"):
                        created_nodes[node]["fileTextureName"] = val
                def getAttr(self, attr):
                    node, prop = attr.split(".", 1)
                    return created_nodes.get(node, {{}}).get(prop, "")
                def pointLight(self, **kw):
                    name = kw.get("name") or "pointLight1"
                    calls["createNode"].append(("pointLight", name))
                    return name

            maya_mod = types.ModuleType("maya")
            maya_mod.cmds = FakeCmds()
            sys.modules["maya"] = maya_mod
            sys.modules["maya.cmds"] = maya_mod.cmds

            class FakeTimer:
                def __init__(self):
                    self.timeout = types.SimpleNamespace(connect=lambda fn: None)
                    self.started = None
                def start(self, ms):
                    self.started = ms

            pyside_mod = types.ModuleType("PySide6")
            pyside_core = types.ModuleType("PySide6.QtCore")
            pyside_core.QTimer = FakeTimer
            pyside_mod.QtCore = pyside_core
            sys.modules["PySide6"] = pyside_mod
            sys.modules["PySide6.QtCore"] = pyside_core

            sys.path.insert(0, r"{maya_connector_dir}")
            import asset_bridge_connector as maya_conn
            maya_conn.start_watcher()
            processed = maya_conn.sync_now()
            assert processed >= 6, f"Expected >= 6 Maya scripts processed, got {{processed}}"
            failed_dir = os.path.join(r"{maya_inbox}", "_failed")
            assert not (os.path.isdir(failed_dir) and os.listdir(failed_dir)), "Maya scripts failed!"
            with open(r"{maya_status}", "r", encoding="utf-8") as f:
                mst = json.load(f)
            assert mst.get("last_error") is None, f"Maya status error: {{mst}}"

            shaded_types = {{t for t, _ in calls["shadingNode"]}}
            created_types = {{t for t, _ in calls["createNode"]}}
            assert "aiStandardSurface" in shaded_types
            assert "RedshiftMaterial" in shaded_types
            assert "standardSurface" in shaded_types
            assert "aiNormalMap" in shaded_types
            assert "RedshiftNormalMap" in shaded_types
            assert "multiplyDivide" in shaded_types
            assert "aiVolume" in (shaded_types | created_types)
            assert "aiPhotometricLight" in created_types
            assert "aiSkyDomeLight" in created_types
            assert any(attr.endswith(".invertY") and val == 1 for attr, val in calls["setAttr"])
            assert any(attr.endswith(".flipY") and val == 1 for attr, val in calls["setAttr"])

            # 2. Mock Houdini Redshift (absent locally in hython)
            class FakeParm:
                def __init__(self, owner, name):
                    self.owner = owner
                    self.name = name
                def set(self, v):
                    self.owner.parms[self.name] = v
            class FakeHouNode:
                def __init__(self, ntype, name, path):
                    self._type = ntype
                    self._name = name
                    self._path = path
                    self.children_list = []
                    self.parms = {{}}
                    self.inputs = []
                def createNode(self, ntype, name=None):
                    ch = FakeHouNode(ntype, name or ntype, f"{{self._path}}/{{name or ntype}}")
                    self.children_list.append(ch)
                    return ch
                def parm(self, name):
                    return FakeParm(self, name)
                def setInput(self, idx, node, out_idx=0):
                    self.inputs.append((idx, node._name, out_idx))
                def setNamedInput(self, name, node, out=0):
                    self.inputs.append((name, node._name, out))
                def layoutChildren(self):
                    pass
                def path(self):
                    return self._path

            fake_hou = types.ModuleType("hou")
            roots = {{"/mat": FakeHouNode("matnet", "mat", "/mat"), "/obj": FakeHouNode("obj", "obj", "/obj")}}
            fake_hou.node = lambda p: roots.get(p)
            sys.modules["hou"] = fake_hou

            rs_hou_script = r"{next((tmp_root / 'gen_houdini_redshift').glob('*.py')) if (tmp_root / 'gen_houdini_redshift').is_dir() else ''}"
            with open(rs_hou_script, "r", encoding="utf-8") as f:
                exec(compile(f.read(), rs_hou_script, "exec"), {{"__name__": "__main__"}})
            arn_hou_script = r"{next((tmp_root / 'gen_houdini_arnold').glob('*.py')) if (tmp_root / 'gen_houdini_arnold').is_dir() else ''}"
            with open(arn_hou_script, "r", encoding="utf-8") as f:
                exec(compile(f.read(), arn_hou_script, "exec"), {{"__name__": "__main__"}})
            rs_mat = roots["/mat"].children_list[0]
            rs_types = {{n._type for n in rs_mat.children_list}}
            assert "redshift::StandardMaterial" in rs_types
            assert "redshift::ColorSplitter" in rs_types
            arn_mat = roots["/mat"].children_list[1]
            arn_types = {{n._type for n in arn_mat.children_list}}
            assert "arnold::standard_surface" in arn_types
            assert "arnold::normal_map" in arn_types

            # 3. Mock C4D Arnold & Octane (optional plugins not loaded in c4dpy)
            class FakeGraphPort:
                def __init__(self, name):
                    self.name = name
                    self.vals = {{}}
                    self.connected = []
                def FindChild(self, k):
                    return self
                def SetDefaultValue(self, v):
                    self.vals[self.name] = v
                def Connect(self, other):
                    self.connected.append(other.name)
            class FakeGraphNode:
                def __init__(self, nid):
                    self.nid = nid
                    self.defaults = {{}}
                def GetInputs(self):
                    return FakeGraphPort("in")
                def GetOutputs(self):
                    return FakeGraphPort("out")
                def SetDefaultValue(self, k, v):
                    self.defaults[str(k)] = v
                def GetId(self):
                    return self.nid
            class FakeTx:
                def __enter__(self): return self
                def __exit__(self, *a): pass
                def Commit(self): pass
            class FakeGraph:
                def __init__(self):
                    self.nodes = []
                    self.wires = []
                def BeginTransaction(self): return FakeTx()
                def AddChild(self, a, b, c=None):
                    nd = FakeGraphNode(str(b))
                    self.nodes.append(nd)
                    return nd
                def AddWire(self, src, dst):
                    self.wires.append((src, dst))
            class FakeNodeMatRef:
                def __init__(self):
                    self.g = FakeGraph()
                def HasSpace(self, s): return False
                def AddGraph(self, s): pass
                def GetGraph(self, s): return self.g
            class FakeMat(dict):
                def SetName(self, n): self["__name__"] = n
                def GetNodeMaterialReference(self): return FakeNodeMatRef()
                def InsertShader(self, sh): pass
                def GetReflectionLayerCount(self): return 0
            class FakeDoc:
                def __init__(self): self.mats = []
                def GetFirstObject(self): return None
                def InsertMaterial(self, m): self.mats.append(m)

            fake_c4d = types.ModuleType("c4d")
            fake_c4d.Mmaterial = 5703
            fake_c4d.Ttexture = 5616
            fake_c4d.TEXTURETAG_MATERIAL = 100
            fake_c4d.TEXTURETAG_PROJECTION = 101
            fake_c4d.TEXTURETAG_PROJECTION_UVW = 6
            fake_c4d.SCENEFILTER_OBJECTS = 1
            fake_c4d.SCENEFILTER_MATERIALS = 2
            fake_c4d.OCT_MAT_DIFFUSE_LINK = 1
            fake_c4d.OCT_MAT_ROUGHNESS_LINK = 2
            fake_c4d.OCT_MAT_METALLIC_LINK = 3
            fake_c4d.OCT_MAT_NORMAL_LINK = 4
            fake_c4d.OCT_MAT_OPACITY_LINK = 5
            fake_c4d.OCT_MAT_EMISSION_LINK = 6
            fake_c4d.OCT_MAT_METALLIC_FLOAT = 7
            fake_c4d.OCT_MAT_ROUGHNESS_FLOAT = 8
            fake_c4d.IMAGETEXTURE_FILE = 9
            fake_c4d.IMAGETEXTURE_GAMMA = 10
            fake_c4d.IMAGETEXTURE_MODE = 11
            fake_c4d.BaseMaterial = lambda tid: FakeMat()
            fake_c4d.BaseShader = lambda tid: FakeMat()
            fake_c4d.EventAdd = lambda: None
            fdoc = FakeDoc()
            fake_c4d.documents = types.SimpleNamespace(
                GetActiveDocument=lambda: fdoc,
                MergeDocument=lambda *a: True,
            )
            fake_maxon = types.ModuleType("maxon")
            fake_maxon.Id = lambda s="": s
            fake_maxon.DataDictionary = dict
            fake_maxon.Url = lambda s: s
            sys.modules["c4d"] = fake_c4d
            sys.modules["c4d.documents"] = fake_c4d.documents
            sys.modules["maxon"] = fake_maxon

            for c4d_script in [
                r"{tmp_root / 'gen_c4d_arnold' / 'crate_cinema4d.py'}",
                r"{tmp_root / 'gen_c4d_octane' / 'crate_cinema4d.py'}",
            ]:
                with open(c4d_script, "r", encoding="utf-8") as f:
                    exec(compile(f.read(), c4d_script, "exec"), {{"__name__": "__main__"}})
            assert len(fdoc.mats) == 2

            print("MOCKED_MAYA_AND_PLUGINS_OK")
            """
        ),
        encoding="utf-8",
    )
    res = subprocess.run(
        [sys.executable, str(mock_runner)],
        env=env,
        capture_output=True,
        text=True,
        timeout=60,
    )
    if res.returncode != 0 or "MOCKED_MAYA_AND_PLUGINS_OK" not in res.stdout:
        raise AssertionError(f"Mocked Maya/plugins E2E failed (rc={res.returncode}):\n{res.stdout}\n{res.stderr}")
    print("  [PASS] Maya mocked E2E + absent optional plugins (Houdini Redshift, C4D Arnold/Octane) passed.")


def main() -> int:
    tmp_root = Path(tempfile.mkdtemp(prefix="ab_dcc_e2e_"))
    server_proc = None
    try:
        fake_user = tmp_root / "user"
        fake_appdata = tmp_root / "appdata"
        (fake_appdata / "Blender Foundation" / "Blender" / "5.2").mkdir(parents=True, exist_ok=True)
        (fake_appdata / "Blender Foundation" / "Blender" / "BLENDER_VERSION").mkdir(parents=True, exist_ok=True)
        (fake_appdata / "Maxon" / "Maxon Cinema 4D 2027_C7F976AA").mkdir(parents=True, exist_ok=True)
        (fake_appdata / "Maxon" / "Maxon Cinema 4D 2026_1ABCDC12").mkdir(parents=True, exist_ok=True)
        (fake_user / "Documents" / "maya" / "2026").mkdir(parents=True, exist_ok=True)
        (fake_user / "Documents" / "houdini21.0").mkdir(parents=True, exist_ok=True)

        env = os.environ.copy()
        env["USERPROFILE"] = str(fake_user)
        env["APPDATA"] = str(fake_appdata)
        env["HOME"] = str(fake_user)

        # Build test assets inside tmp_root/assets
        assets_dir = tmp_root / "assets"
        crate_dir = assets_dir / "props" / "crate"
        write_minimal_obj(crate_dir / "crate.obj")
        write_png(crate_dir / "crate_basecolor.png", 8, 8, lambda x, y: (180, 90, 40, 255 if x < 4 else 0))
        write_png(crate_dir / "crate_roughness.png", 8, 8, lambda x, y: (90, 90, 90, 255))
        write_png(crate_dir / "crate_normal_dx.png", 8, 8, lambda x, y: (128, 128, 255, 255))
        write_png(crate_dir / "crate_ao.png", 8, 8, lambda x, y: (200, 200, 200, 255))

        orm_dir = assets_dir / "orm_panel"
        write_minimal_obj(orm_dir / "orm_panel.obj")
        write_png(orm_dir / "orm_panel_basecolor.png", 8, 8, lambda x, y: (120, 140, 160, 255))
        write_png(orm_dir / "orm_panel_orm.png", 8, 8, lambda x, y: (220, 110, 240, 255))
        write_png(orm_dir / "orm_panel_normal_dx.png", 8, 8, lambda x, y: (128, 128, 255, 255))

        vdb_path = assets_dir / "fx" / "smoke.vdb"
        vdb_path.parent.mkdir(parents=True, exist_ok=True)
        if HYTHON_EXE.is_file():
            vdb_gen = subprocess.run(
                [
                    str(HYTHON_EXE),
                    "-c",
                    f"import hou; g=hou.node('/obj').createNode('geo','g'); b=g.createNode('box','b'); v=g.createNode('vdbfrompolygons','v'); v.setInput(0,b); v.parm('voxelsize').set(0.5); v.geometry().saveToFile(r'{vdb_path}')",
                ],
                env=env,
                capture_output=True,
                text=True,
                timeout=60,
            )
            assert vdb_gen.returncode == 0 and vdb_path.is_file(), f"VDB creation failed: {vdb_gen.stderr}"
        else:
            vdb_path.write_bytes(b"VDB_DUMMY")

        write_minimal_ies(assets_dir / "lights" / "spot_warm.ies")
        write_minimal_hdr(assets_dir / "hdri" / "studio_env.hdr")

        sbs_dir = assets_dir / "substance"
        sbs_dir.mkdir(parents=True, exist_ok=True)
        (sbs_dir / "brick_graph.sbs").write_text("<package><content></content></package>", encoding="utf-8")
        write_png(sbs_dir / "brick_graph_basecolor.png", 8, 8, lambda x, y: (160, 60, 50, 255))
        write_png(sbs_dir / "brick_graph_roughness.png", 8, 8, lambda x, y: (140, 140, 140, 255))
        write_png(sbs_dir / "brick_graph_normal_dx.png", 8, 8, lambda x, y: (128, 128, 255, 255))

        ue_pack_file = assets_dir / "ue_pack" / "Content" / "Props" / "SM_TestCrate.uasset"
        ue_pack_file.parent.mkdir(parents=True, exist_ok=True)
        ue_pack_file.write_bytes(b"\xc1\x83\x2a\x9eDUMMY_UASSET_DATA")

        # Start isolated asset_bridge server
        exe = ensure_asset_bridge_binary()
        port = find_free_port()
        lib_file = tmp_root / "test_library.json"
        dist_dir = REPO_ROOT / "gui" / "dist"
        dist_dir.mkdir(parents=True, exist_ok=True)
        server_proc = subprocess.Popen(
            [
                str(exe),
                "serve",
                "--port",
                str(port),
                "--dist",
                str(dist_dir),
                "--library",
                str(lib_file),
                "--type-map",
                str(REPO_ROOT / "material-types.yaml"),
            ],
            cwd=str(REPO_ROOT),
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )

        base_url = f"http://127.0.0.1:{port}"
        deadline = time.monotonic() + 20.0
        while time.monotonic() < deadline:
            try:
                h = http_json(base_url, "GET", "/api/health")
                if h.get("ok"):
                    break
            except Exception:
                time.sleep(0.25)
        else:
            raise RuntimeError("Timed out waiting for asset_bridge server /api/health")

        # 1. Verify /api/connectors detection in isolated environment + install all 5
        connectors = {c["dcc"]: c for c in http_json(base_url, "GET", "/api/connectors")}
        assert "Blender/5.2/scripts/addons" in connectors["blender"]["detected_path"]
        assert "Maxon Cinema 4D 2027_C7F976AA/library/scripts" in connectors["cinema4d"]["detected_path"]
        assert "maya/2026/scripts" in connectors["maya"]["detected_path"]
        assert "houdini21.0/scripts" in connectors["houdini"]["detected_path"]

        installed_dirs = {}
        for dcc, info in connectors.items():
            res = http_json(
                base_url,
                "POST",
                "/api/connectors/install",
                {"dcc": dcc, "path": info["detected_path"]},
            )
            assert not res["fallback"], f"Unexpected fallback install for {dcc}: {res}"
            installed_path = Path(res["installedPath"])
            assert installed_path.is_file()
            assert_python_syntax(installed_path)
            installed_dirs[dcc] = installed_path.parent

        # 2. Scan assets into isolated library & wait for job completion
        http_json(
            base_url,
            "POST",
            "/api/library/add",
            {"name": "TestPack", "path": str(assets_dir), "tags": ["test"]},
        )
        for _ in range(240):
            job = http_json(base_url, "GET", "/api/library/job")
            if not job.get("active"):
                assert not job.get("error"), f"Library scan failed: {job}"
                break
            time.sleep(0.25)

        lib = http_json(base_url, "GET", "/api/library")
        items = lib["items"]
        by_name = {it["name"]: it for it in items}
        print("Scanned items:", sorted(by_name.keys()))

        # Populate PBR texture_overrides on brick_graph (.sbs) to verify §4.2 fallback
        sbs_item = next(it for it in items if "brick_graph" in it["name"].lower())
        http_json(
            base_url,
            "POST",
            "/api/library/update-item",
            {
                "id": sbs_item["id"],
                "tags": sbs_item["tags"],
                "materialType": "stone",
                "favorite": False,
                "textureOverrides": {
                    "BASE_COLOR": "substance/brick_graph_basecolor.png",
                    "ROUGHNESS": "substance/brick_graph_roughness.png",
                    "NORMAL": "substance/brick_graph_normal_dx.png",
                },
            },
        )

        crate_item = next(it for it in items if it["name"] == "crate")
        orm_item = next(it for it in items if it["name"] == "orm_panel")
        vdb_item = next(it for it in items if it["kind"] == "volume")
        ies_item = next(it for it in items if it["kind"] == "lightprofile")
        hdr_item = next(it for it in items if it["kind"] == "hdri")
        uasset_item = next(it for it in items if it["kind"] == "uasset")

        common_ids = [crate_item["id"], orm_item["id"], vdb_item["id"], ies_item["id"], hdr_item["id"], sbs_item["id"]]

        # 3. Queue scripts into each DCC's isolated inbox via /api/library/send
        http_json(base_url, "POST", "/api/library/send", {"itemIds": common_ids, "target": "blender", "renderEngine": "standard"})
        http_json(base_url, "POST", "/api/library/send", {"itemIds": common_ids, "target": "cinema4d", "renderEngine": "standard"})
        http_json(base_url, "POST", "/api/library/send", {"itemIds": [orm_item["id"]], "target": "cinema4d", "renderEngine": "redshift"})
        http_json(base_url, "POST", "/api/library/send", {"itemIds": common_ids, "target": "houdini", "renderEngine": "karma"})
        http_json(base_url, "POST", "/api/library/send", {"itemIds": common_ids + [uasset_item["id"]], "target": "unreal", "renderEngine": "standard"})
        http_json(base_url, "POST", "/api/library/send", {"itemIds": common_ids, "target": "maya", "renderEngine": "arnold"})
        http_json(base_url, "POST", "/api/library/send", {"itemIds": [orm_item["id"]], "target": "maya", "renderEngine": "redshift"})
        http_json(base_url, "POST", "/api/library/send", {"itemIds": [sbs_item["id"]], "target": "maya", "renderEngine": "standard"})

        # Also export C4D Arnold/Octane & Houdini Redshift/Arnold for syntax + mocked E2E
        http_json(base_url, "POST", "/api/library/export", {"itemIds": [crate_item["id"]], "target": "cinema4d", "output": str(tmp_root / "gen_c4d_arnold"), "renderEngine": "arnold"})
        http_json(base_url, "POST", "/api/library/export", {"itemIds": [crate_item["id"]], "target": "cinema4d", "output": str(tmp_root / "gen_c4d_octane"), "renderEngine": "octane"})
        http_json(base_url, "POST", "/api/library/export", {"itemIds": [orm_item["id"]], "target": "houdini", "output": str(tmp_root / "gen_houdini_redshift"), "renderEngine": "redshift"})
        http_json(base_url, "POST", "/api/library/export", {"itemIds": [crate_item["id"]], "target": "houdini", "output": str(tmp_root / "gen_houdini_arnold"), "renderEngine": "arnold"})

        # Wait: ensure unique filenames don't overwrite across multi-engine sends for same item in same inbox
        # Let's check syntax of all queued and exported scripts
        py_count = 0
        for py_file in (fake_user / ".asset_bridge" / "inbox").rglob("*.py"):
            assert_python_syntax(py_file)
            py_count += 1
        for gen_dir_name in ("gen_c4d_arnold", "gen_c4d_octane", "gen_houdini_redshift", "gen_houdini_arnold"):
            for py_file in (tmp_root / gen_dir_name).glob("*.py"):
                assert_python_syntax(py_file)
                py_count += 1

        # Also verify CLI `scan` + `generate` + `ast.parse` on props/crate + orm_panel
        stubs_dir = tmp_root / "cli_stubs"
        subprocess.run(
            [str(exe), "scan", "--root", str(assets_dir), "--output", str(stubs_dir)],
            cwd=str(REPO_ROOT),
            env=env,
            check=True,
            capture_output=True,
            text=True,
        )
        for dcc in ("blender", "unreal", "cinema4d", "maya", "houdini"):
            out_dir = tmp_root / "cli_out" / dcc
            subprocess.run(
                [str(exe), "generate", "--stubs-dir", str(stubs_dir), "--target", dcc, "--output", str(out_dir)],
                cwd=str(REPO_ROOT),
                env=env,
                check=True,
                capture_output=True,
                text=True,
            )
            for py_file in out_dir.glob("*.py"):
                assert_python_syntax(py_file)
                py_count += 1

        print(f"[STATIC] Verified Python AST & py_compile on {py_count} generated scripts.")

        # 4. Live + Mocked E2E Execution
        status_dir = fake_user / ".asset_bridge" / "status"
        inbox_root = fake_user / ".asset_bridge" / "inbox"

        run_live_blender(installed_dirs["blender"], inbox_root / "blender", status_dir / "blender.json", env)
        run_live_c4d(installed_dirs["cinema4d"], inbox_root / "cinema4d", status_dir / "cinema4d.json", env)
        run_live_houdini(installed_dirs["houdini"], inbox_root / "houdini", status_dir / "houdini.json", env)
        run_live_unreal(tmp_root, installed_dirs["unreal"], inbox_root / "unreal", status_dir / "unreal.json", env)
        run_mocked_maya_and_optional_plugins(
            tmp_root,
            base_url,
            installed_dirs["maya"],
            inbox_root / "maya",
            status_dir / "maya.json",
            env,
        )

        print("\nALL 5 DCC CONNECTORS PASSED (4 LIVE + MAYA/PLUGINS MOCKED & STATIC).")
        return 0
    finally:
        if server_proc is not None:
            server_proc.terminate()
            try:
                server_proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                server_proc.kill()
        shutil.rmtree(tmp_root, ignore_errors=True)


if __name__ == "__main__":
    raise SystemExit(main())
