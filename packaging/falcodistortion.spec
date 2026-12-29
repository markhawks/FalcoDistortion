# SPDX-License-Identifier: AGPL-3.0-or-later
%global debug_package %{nil}
%global appid io.github.markhawks.FalcoDistortion
Name: falcodistortion
Version: 0.1.0
Release: 0.1.alpha1%{?dist}
Summary: Analog-modelled distortion pedal for guitar and bass on PipeWire, part of Falco Studio
License: AGPL-3.0-or-later AND MIT AND Apache-2.0 AND (Apache-2.0 WITH LLVM-exception) AND BSD-3-Clause AND ISC AND Unicode-3.0
Source0: %{name}-%{version}.tar.gz
BuildRequires: rust cargo gcc clang-libs gtk4-devel pipewire-devel pkgconf-pkg-config desktop-file-utils
Requires: gtk4 >= 4.10
Requires: pipewire

%description
Falco Distortion is a distortion pedal for guitar and bass running as a
PipeWire filter node: a circuit model of the silicon-transistor fuzz of the
Big Muff Pi family (diode-clipping stages solved per sample with
oversampling), an editable shaper curve, input gain, blend, full EQ with
mid frequency, presence, attack, noise gate, bass crossover, true bypass,
factory and user presets, real-signal oscilloscope and meters. It never
changes global PipeWire settings.

%prep
%autosetup -n %{name}-%{version}

%build
cargo build --frozen --release

%install
install -Dm755 target/release/falcodistortion %{buildroot}%{_bindir}/falcodistortion
install -Dm644 packaging/%{appid}.desktop %{buildroot}%{_datadir}/applications/%{appid}.desktop
install -Dm644 packaging/%{appid}.svg %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/%{appid}.svg
# Corresponding source, as the AGPL asks.
install -Dm644 %{SOURCE0} %{buildroot}%{_datadir}/%{name}/source/%{name}-%{version}.tar.gz

%check
desktop-file-validate packaging/%{appid}.desktop
cargo test --frozen --release --workspace

%files
%license COPYING THIRD_PARTY_NOTICES.md
%doc README.md README.it.md ARCHITECTURE.md CHANGELOG.md ROADMAP.md
%{_bindir}/falcodistortion
%{_datadir}/applications/%{appid}.desktop
%{_datadir}/icons/hicolor/scalable/apps/%{appid}.svg
%{_datadir}/%{name}/

%changelog
* Tue Dec 29 2026 Falco Distortion developers - 0.1.0-0.1.alpha1
- First alpha: silicon fuzz circuit model, oversampling, shaper curve editor,
  EQ, gate, crossover, blend, true bypass, presets, PipeWire filter node,
  Falco Studio, Space Pirate and Hellfire themes, Falco Mixer coexistence.
