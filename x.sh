#!/usr/bin/env sh
# Runs cargo with the MSVC linker, libraries and headers set explicitly. On this machine rustc
# does not detect the Build Tools by itself, and Git Bash's own `link` shadows the MSVC linker.
# Usage: ./x.sh test --workspace
set -eu

case "$(uname -s)" in
MINGW* | MSYS* | CYGWIN*)
	vc="/c/Program Files (x86)/Microsoft Visual Studio/2022/BuildTools/VC/Tools/MSVC"
	if [ ! -d "$vc" ]; then
		finder="/c/Program Files (x86)/Microsoft Visual Studio/Installer/vswhere.exe"
		install="$("$finder" -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath | tr -d '\r')"
		[ -n "$install" ] || { echo "MSVC tools not found" >&2; exit 1; }
		vc="$(cygpath -u "$install")/VC/Tools/MSVC"
	fi
	msvc="$vc/$(ls "$vc" | grep "^[0-9]" | sort -V | tail -n 1)"
	kits="/c/Program Files (x86)/Windows Kits/10"
	if [ ! -d "$kits/Lib" ]; then
		root="$(MSYS2_ARG_CONV_EXCL='*' reg.exe query 'HKLM\SOFTWARE\Microsoft\Windows Kits\Installed Roots' /v KitsRoot10 | tr -d '\r' | sed -n 's/^.*REG_SZ[[:space:]]*//p')"
		[ -n "$root" ] || { echo "Windows SDK not found" >&2; exit 1; }
		kits="$(cygpath -u "$root")"
	fi
	sdk_version="$(ls "$kits/Lib" | grep "^[0-9]" | sort -V | while read -r v; do
		if [ -f "$kits/Lib/$v/um/x64/kernel32.lib" ] && [ -d "$kits/Include/$v/ucrt" ]; then echo "$v"; fi
	done | tail -n 1)"
	[ -n "$sdk_version" ] || { echo "No complete Windows SDK found" >&2; exit 1; }
	win() { cygpath -w "$1"; }
	CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER="$(win "$msvc/bin/Hostx64/x64/link.exe")"
	CC_x86_64_pc_windows_msvc="$(win "$msvc/bin/Hostx64/x64/cl.exe")"
	AR_x86_64_pc_windows_msvc="$(win "$msvc/bin/Hostx64/x64/lib.exe")"
	LIB="$(win "$msvc/lib/x64");$(win "$kits/Lib/$sdk_version/ucrt/x64");$(win "$kits/Lib/$sdk_version/um/x64")"
	INCLUDE="$(win "$msvc/include");$(win "$kits/Include/$sdk_version/ucrt");$(win "$kits/Include/$sdk_version/um");$(win "$kits/Include/$sdk_version/shared")"
	export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER CC_x86_64_pc_windows_msvc AR_x86_64_pc_windows_msvc LIB INCLUDE
	case " $* " in
	*" --target aarch64-linux-android "* | *" --target=aarch64-linux-android "*)
		if [ -z "${CC_aarch64_linux_android:-}" ]; then
			ndk="${ANDROID_NDK_HOME:-}"
			if [ -z "$ndk" ]; then
				sdk="${ANDROID_HOME:-$(cygpath -u "$LOCALAPPDATA")/Android/Sdk}"
				for dir in /d/android/sdk/ndk "$sdk/ndk"; do
					if [ -d "$dir" ]; then
						ndk="$dir/$(ls "$dir" | sort -V | tail -n 1)"
						break
					fi
				done
			fi
			if [ -n "$ndk" ]; then
				llvm="$ndk/toolchains/llvm/prebuilt/windows-x86_64/bin"
				export CC_aarch64_linux_android="$llvm/clang.exe"
				export CFLAGS_aarch64_linux_android="--target=aarch64-linux-android26"
				export AR_aarch64_linux_android="$llvm/llvm-ar.exe"
			fi
		fi
		;;
	esac
	;;
esac

exec cargo "$@"
