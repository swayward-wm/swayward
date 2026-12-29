{
  lib,
  cairo,
  dbus,
  eudev,
  fetchFromGitHub,
  installShellFiles,
  libdisplay-info_0_3,
  libgbm,
  libglvnd,
  libinput,
  libxkbcommon,
  nix-update-script,
  pango,
  pipewire,
  pkg-config,
  python3,
  rustPlatform,
  seatd,
  systemdLibs,
  versionCheckHook,
  wayland,
  withDbus ? true,
  withDinit ? false,
  withScreencastSupport ? true,
  withSystemd ? true,
}:

rustPlatform.buildRustPackage (finalAttrs: {
  pname = "swayward";
  version = "26.10.0-beta.5";

  src = fetchFromGitHub {
    owner = "swayward-wm";
    repo = "swayward";
    tag = "swayward-v${finalAttrs.version}";
    hash = "sha256-3aU0r6ZCH6nNb9JOz5dRrl4bu4LHTFGJEGeHbyrnCfc=";
  };

  cargoHash = "sha256-dmnZ77q0KbBdcVwmKIV5KuZVJ9LMn6kymULM5rnUelA=";

  __structuredAttrs = true;
  strictDeps = true;

  postPatch = ''
    patchShebangs resources/swayward-session contrib/sway-to-kdl
    substituteInPlace resources/swayward.service \
      --replace-fail 'ExecStart=swayward' "ExecStart=$out/bin/swayward"
  '';

  nativeBuildInputs = [
    installShellFiles
    pkg-config
    rustPlatform.bindgenHook
  ];

  buildInputs = [
    cairo
    libdisplay-info_0_3
    libgbm
    libglvnd
    libinput
    libxkbcommon
    pango
    python3
    seatd
    wayland
  ]
  ++ lib.optional (withDbus || withScreencastSupport || withSystemd) dbus
  ++ lib.optional withScreencastSupport pipewire
  ++ lib.optional withSystemd systemdLibs
  ++ lib.optional (!withSystemd) eudev;

  buildFeatures =
    lib.optional withDbus "dbus"
    ++ lib.optional withDinit "dinit"
    ++ lib.optional withScreencastSupport "xdp-gnome-screencast"
    ++ lib.optional withSystemd "systemd";
  buildNoDefaultFeatures = true;
  cargoBuildFlags = [
    "--package"
    "swayward"
    "--package"
    "swayward-ipc"
  ];

  # Test suite requires an EGL display and the network-fetched sway-ipc-oracle cache; runs in upstream CI.
  doCheck = false;

  postInstall = ''
    installShellCompletion --cmd swayward \
      --bash <($out/bin/swayward completions bash) \
      --fish <($out/bin/swayward completions fish) \
      --nushell <($out/bin/swayward completions nushell) \
      --zsh <($out/bin/swayward completions zsh)

    install -Dm755 contrib/sway-to-kdl $out/bin/swayward-sway-to-kdl
    install -Dm644 resources/swayward.desktop -t $out/share/wayland-sessions
    install -Dm644 resources/swayward-portals.conf -t $out/share/xdg-desktop-portal
  ''
  + lib.optionalString withSystemd ''
    install -Dm755 resources/swayward-session $out/bin/swayward-session
    install -Dm644 resources/swayward{.service,-shutdown.target} -t $out/lib/systemd/user
  '';

  env = {
    RUSTFLAGS = toString (
      map (arg: "-C link-arg=" + arg) [
        "-Wl,--push-state,--no-as-needed"
        "-lEGL"
        "-lwayland-client"
        "-Wl,--pop-state"
      ]
    );
    SWAYWARD_BUILD_COMMIT = "swayward-v${finalAttrs.version}";
  };

  nativeInstallCheckInputs = [ versionCheckHook ];
  versionCheckProgramArg = "-V";
  doInstallCheck = true;

  passthru = {
    providedSessions = [ "swayward" ];
    updateScript = nix-update-script {
      extraArgs = [
        "--version-regex"
        "swayward-v(.*)"
      ];
    };
  };

  meta = {
    description = "i3/sway-compatible Wayland compositor based on niri";
    homepage = "https://github.com/swayward-wm/swayward";
    changelog = "https://github.com/swayward-wm/swayward/releases/tag/swayward-v${finalAttrs.version}";
    license = with lib.licenses; [
      gpl3Plus
      mit
    ];
    maintainers = with lib.maintainers; [ martintrojer ];
    mainProgram = "swayward";
    platforms = lib.platforms.linux;
  };
})
