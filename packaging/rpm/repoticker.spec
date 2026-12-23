# Prebuilt candidate: keep the previously verified ELF bytes unchanged.
%global debug_package %{nil}
%global _build_id_links none
%global __strip /bin/true
Name: repoticker
Version: %{repoticker_version}
Release: 1
Summary: Lightweight Git and GitHub Actions tray companion
License: Apache-2.0
URL: https://morozhenko.com/en/repoticker/
Source0: RepoTicker-%{version}-linux-x64.tar.gz
ExclusiveArch: x86_64
# ELF dependency generation remains enabled, including versioned symbols.
Requires: libgtk-layer-shell.so.0()(64bit)
Requires: libayatana-appindicator3.so.1()(64bit)
Requires: libwebkit2gtk-4.1.so.0()(64bit)
Requires: libgtk-3.so.0()(64bit)
Requires: git

%description
Local-first Git and GitHub activity companion for desktop users.

%prep
%setup -q -n RepoTicker-%{version}-linux-x64

%build
# Application compilation already occurred in the validated Linux build.

%install
install -Dm755 usr/bin/repoticker %{buildroot}/usr/bin/repoticker
install -Dm644 usr/lib/repoticker/gstreamer-1.0/libgsttauriasset.so %{buildroot}/usr/lib/repoticker/gstreamer-1.0/libgsttauriasset.so
install -Dm644 usr/share/applications/repoticker.desktop %{buildroot}/usr/share/applications/repoticker.desktop
install -Dm644 usr/share/icons/hicolor/256x256/apps/repoticker.png %{buildroot}/usr/share/icons/hicolor/256x256/apps/repoticker.png
install -Dm644 LICENSE %{buildroot}/usr/share/licenses/repoticker/LICENSE
install -Dm644 NOTICE %{buildroot}/usr/share/licenses/repoticker/NOTICE

%files
%license /usr/share/licenses/repoticker/LICENSE
%license /usr/share/licenses/repoticker/NOTICE
/usr/bin/repoticker
%dir /usr/lib/repoticker
%dir /usr/lib/repoticker/gstreamer-1.0
/usr/lib/repoticker/gstreamer-1.0/libgsttauriasset.so
/usr/share/applications/repoticker.desktop
/usr/share/icons/hicolor/256x256/apps/repoticker.png
