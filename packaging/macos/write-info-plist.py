#!/usr/bin/env python3
"""Write the shared development/preview application bundle identity."""
import argparse
import pathlib
import plistlib


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", type=pathlib.Path)
    parser.add_argument("version")
    args = parser.parse_args()
    # Both packaging paths supply the actual workspace package version.
    # Exclusive creation avoids replacing any existing bundle metadata.
    with args.path.open("xb") as stream:
        plistlib.dump(
            {
                "CFBundleDevelopmentRegion": "zh_CN",
                "CFBundleDisplayName": "Volsift",
                "CFBundleExecutable": "Volsift",
                "CFBundleIconFile": "Volsift.icns",
                "CFBundleIdentifier": "io.github.bruceblink.volsift",
                "CFBundleInfoDictionaryVersion": "6.0",
                "CFBundleName": "Volsift",
                "CFBundlePackageType": "APPL",
                "CFBundleShortVersionString": args.version,
                "CFBundleVersion": args.version,
                "LSApplicationCategoryType": "public.app-category.utilities",
                "LSMinimumSystemVersion": "14.0",
                "NSHighResolutionCapable": True,
            },
            stream,
        )


if __name__ == "__main__":
    main()
