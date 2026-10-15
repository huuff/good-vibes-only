{
  lib,
  stdenvNoCC,
  fetchurl,
  appimageTools,
  undmg,
}:

let
  pname = "orca";
  version = "1.4.224";

  sources = {
    x86_64-linux = {
      url = "https://github.com/stablyai/orca/releases/download/v${version}/orca-linux.AppImage";
      hash = "sha256-sf6RAtmH012X622cJ0qT2elRqtvoZPwiUaMVAj9gx0Y=";
    };
    aarch64-linux = {
      url = "https://github.com/stablyai/orca/releases/download/v${version}/orca-linux-arm64.AppImage";
      hash = "sha256-KHw05kvaE0jNRkRRlL0G0ODqbzXXdfdAXAphFHFHs00=";
    };
    aarch64-darwin = {
      url = "https://github.com/stablyai/orca/releases/download/v${version}/orca-macos-arm64.dmg";
      hash = "sha256-c4L14NGn9cglPBfJddx4FxD+xn+4z7r50RwDv8YLquE=";
    };
  };

  src = fetchurl sources.${stdenvNoCC.hostPlatform.system};

  meta = {
    description = "Agent development environment for running coding agents";
    homepage = "https://www.onorca.dev";
    license = lib.licenses.asl20;
    sourceProvenance = [ lib.sourceTypes.binaryNativeCode ];
    platforms = lib.attrNames sources;
    mainProgram = "orca";
  };
in
if stdenvNoCC.hostPlatform.isDarwin then
  stdenvNoCC.mkDerivation {
    inherit
      pname
      version
      src
      meta
      ;
    nativeBuildInputs = [ undmg ];
    sourceRoot = ".";
    installPhase = ''
      runHook preInstall
      mkdir -p "$out/Applications"
      cp -R Orca.app "$out/Applications/"
      runHook postInstall
    '';
  }
else
  appimageTools.wrapType2 {
    inherit
      pname
      version
      src
      meta
      ;
    extraInstallCommands =
      let
        contents = appimageTools.extractType2 { inherit pname version src; };
      in
      ''
        install -Dm444 ${contents}/orca-ide.desktop $out/share/applications/orca.desktop
        substituteInPlace $out/share/applications/orca.desktop \
          --replace-fail 'Exec=AppRun %U' 'Exec=orca %U'
        mkdir -p $out/share
        cp -r ${contents}/usr/share/icons $out/share/
      '';
  }
