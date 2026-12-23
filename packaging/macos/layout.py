#!/usr/bin/env python3
"""How the disk image's window looks: CamTux on the left, Applications on the
right, to drag from one to the other.   layout.py FOLDER_OF_THE_IMAGE
(needs: pip install ds_store)"""
import sys
from ds_store import DSStore

with DSStore.open(sys.argv[1] + "/.DS_Store", "w+") as d:
    d["."]["bwsp"] = {
        "ShowStatusBar": False, "ShowToolbar": False, "ShowTabView": False, "ShowPathbar": False, "ShowSidebar": False,
        "ContainerShowSidebar": False, "PreviewPaneVisibility": False, "SidebarWidth": 0,
        "WindowBounds": "{{300, 300}, {560, 380}}",
    }
    d["."]["icvp"] = {
        "viewOptionsVersion": 1, "backgroundType": 0, "backgroundColorRed": 1.0, "backgroundColorGreen": 1.0, "backgroundColorBlue": 1.0,
        "gridOffsetX": 0.0, "gridOffsetY": 0.0, "gridSpacing": 100.0, "arrangeBy": "none", "showIconPreview": True, "showItemInfo": False,
        "labelOnBottom": True, "textSize": 13.0, "iconSize": 112.0, "scrollPositionX": 0.0, "scrollPositionY": 0.0,
    }
    d["CamTux.app"]["Iloc"] = (150, 130)
    d["Applications"]["Iloc"] = (410, 130)
    d["First start.txt"]["Iloc"] = (280, 280)
