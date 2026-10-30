{
  config,
  lib,
  pkgs,
  ...
}:

let
  cfg = config.programs.orca;

  # Byte-exact copies of the managed hook commands Orca installs
  # (stablyai/orca v1.4.245, out/main/chunks/hook-service-*.js `Cn`/`Sn`
  # and managed-agent-hook-controls-*.js `Ui`). Orca's status check compares
  # command bytes, so matching them makes Orca read these declarative
  # entries as its own instead of trying to rewrite the harness config
  # files (which are read-only store symlinks). The
  # ~/.orca/agent-hooks/*.sh scripts stay Orca-owned: the app writes and
  # refreshes them, and until it does the commands drain stdin and exit 0
  # (printing `{}` for Claude, whose permission hooks fail closed on
  # empty stdout).
  # ponytail: coupled to Orca's current command format; re-derive from
  # upstream if an Orca update reports the hooks as not installed.
  drain = "{ command -p cat 2>/dev/null || cat; } >/dev/null 2>&1 || :";
  neutralJson = "printf '{}\\n'";
  # Branch taken when the launcher script is missing on POSIX.
  neutralFallback = "${drain}; ${neutralJson}";
  # Branch taken on Windows shells: emit `{}`, bail unless Orca's env is
  # present, then drain.
  envGuard = "if [ -z \"\${ORCA_AGENT_HOOK_PORT-}\" ] || [ -z \"\${ORCA_AGENT_HOOK_TOKEN-}\" ] || [ -z \"\${ORCA_PANE_KEY-}\" ]; then exit 0; fi";
  winFallback = "${neutralJson}; ${envGuard}; ${drain}";

  claudePosixScript = "\"\${HOME-}/.orca/agent-hooks/claude-hook.sh\"";
  runClaudePosixScript = "ORCA_HOOK_AGENT_PID=\"\${PPID:-}\"; export ORCA_HOOK_AGENT_PID; /bin/sh ${claudePosixScript}";

  claudeHookCommand =
    let
      posixScript = claudePosixScript;
      runPosixScript = runClaudePosixScript;
      winScript = "\"\${HOME-}/.orca/agent-hooks/claude-hook.cmd\"";
      powershell = "\"\${SYSTEMROOT-}/System32/WindowsPowerShell/v1.0/powershell.exe\"";
      # base64(utf16le("$ProgressPreference='SilentlyContinue'; try {
      # Set-ExecutionPolicy -Scope Process ... } catch {}; " + the
      # PowerShell launcher for ~/.orca/agent-hooks/claude-hook.cmd)).
      encodedPowershellCommand = "JABQAHIAbwBnAHIAZQBzAHMAUAByAGUAZgBlAHIAZQBuAGMAZQA9ACcAUwBpAGwAZQBuAHQAbAB5AEMAbwBuAHQAaQBuAHUAZQAnADsAIAB0AHIAeQAgAHsAIABTAGUAdAAtAEUAeABlAGMAdQB0AGkAbwBuAFAAbwBsAGkAYwB5ACAALQBTAGMAbwBwAGUAIABQAHIAbwBjAGUAcwBzACAALQBFAHgAZQBjAHUAdABpAG8AbgBQAG8AbABpAGMAeQAgAEIAeQBwAGEAcwBzACAALQBGAG8AcgBjAGUAIAAtAEUAcgByAG8AcgBBAGMAdABpAG8AbgAgAFMAaQBsAGUAbgB0AGwAeQBDAG8AbgB0AGkAbgB1AGUAIAB9ACAAYwBhAHQAYwBoACAAewB9ADsAIAAkAGgAbwBtAGUAUABhAHQAaAAgAD0AIAAkAGUAbgB2ADoASABPAE0ARQAgAC0AcgBlAHAAbABhAGMAZQAgACcAXgAvACgAWwBBAC0AWgBhAC0AegBdACkALwAnACwAIAAnACQAMQA6AC8AJwA7ACAAJABzAGMAcgBpAHAAdABQAGEAdABoACAAPQAgAEoAbwBpAG4ALQBQAGEAdABoACAAJABoAG8AbQBlAFAAYQB0AGgAIAAnAC4AbwByAGMAYQBcAGEAZwBlAG4AdAAtAGgAbwBvAGsAcwBcAGMAbABhAHUAZABlAC0AaABvAG8AawAuAGMAbQBkACcAOwAgAGkAZgAgACgAVABlAHMAdAAtAFAAYQB0AGgAIAAtAEwAaQB0AGUAcgBhAGwAUABhAHQAaAAgACQAcwBjAHIAaQBwAHQAUABhAHQAaAAgAC0AUABhAHQAaABUAHkAcABlACAATABlAGEAZgApACAAewAgACYAIAAkAHMAYwByAGkAcAB0AFAAYQB0AGgAOwAgAGUAeABpAHQAIAAkAEwAQQBTAFQARQBYAEkAVABDAE8ARABFACAAfQA7ACAAVwByAGkAdABlAC0ATwB1AHQAcAB1AHQAIAAnAHsAfQAnADsAIABpAGYAIAAoAC0AbgBvAHQAIAAkAGUAbgB2ADoATwBSAEMAQQBfAEEARwBFAE4AVABfAEgATwBPAEsAXwBQAE8AUgBUACAALQBvAHIAIAAtAG4AbwB0ACAAJABlAG4AdgA6AE8AUgBDAEEAXwBBAEcARQBOAFQAXwBIAE8ATwBLAF8AVABPAEsARQBOACAALQBvAHIAIAAtAG4AbwB0ACAAJABlAG4AdgA6AE8AUgBDAEEAXwBQAEEATgBFAF8ASwBFAFkAKQAgAHsAIABlAHgAaQB0ACAAMAAgAH0AOwAgAFsAQwBvAG4AcwBvAGwAZQBdADoAOgBJAG4ALgBSAGUAYQBkAFQAbwBFAG4AZAAoACkAIAB8ACAATwB1AHQALQBOAHUAbABsADsAIABlAHgAaQB0ACAAMAA=";
      powershellInvocation = "${powershell} -NoProfile -EncodedCommand ${encodedPowershellCommand}";
      encodedWinBranch = "if [ -f ${powershell} ]; then ${powershellInvocation}; else ${winFallback}; fi";
      winBranch = "if [ -f ${winScript} ]; then case \"\${HOME-}\" in *\\&*|*\\^*|*\\(*|*\\)*|*\\;*|*,*|*=*|*%*|*\\!*) ${encodedWinBranch} ;; *) ${winScript} ;; esac; else ${winFallback}; fi";
      posixBranch = "if [ -f ${posixScript} ] && [ -r ${posixScript} ] && [ -x ${posixScript} ]; then ${runPosixScript}; else ${neutralFallback}; fi";
      noHomeBranch = "case \"\${OSTYPE-}\" in msys*|cygwin*|win32*) ${winFallback} ;; *) ${neutralFallback} ;; esac";
    in
    "if [ -z \"\${HOME-}\" ]; then ${noHomeBranch}; else case \"\${OSTYPE-}\" in msys*|cygwin*|win32*) ${winBranch} ;; *) ${posixBranch} ;; esac; fi";

  # PostCompact is the one Claude event Orca installs without the Windows
  # launcher branches: it requires HOME, and the fallback only drains
  # stdin (no `{}`, since PostCompact output is ignored).
  claudePostCompactHookCommand = "if [ -n \"\${HOME-}\" ] && [ -f ${claudePosixScript} ] && [ -r ${claudePosixScript} ] && [ -x ${claudePosixScript} ]; then ${runClaudePosixScript}; else ${drain}; fi";

  codexHookCommand =
    let
      rootScript = "\"\${ORCA_AGENT_HOOK_ROOT-}/agent-hooks/codex-hook.sh\"";
      homeScript = "\"\${HOME-}/.orca/agent-hooks/codex-hook.sh\"";
    in
    lib.concatStringsSep " " [
      ": orca-agent-hook-form=1;"
      "if [ -n \"\${ORCA_PANE_KEY-}\" ] && [ -n \"\${ORCA_AGENT_HOOK_ROOT-}\" ] && [ -f ${rootScript} ]; then /bin/sh ${rootScript} || :;"
      "elif [ -z \"\${ORCA_AGENT_HOOK_ROOT-}\" ] && [ -n \"\${ORCA_PANE_KEY-}\" ] && [ -n \"\${ORCA_AGENT_HOOK_PORT-}\" ] && [ -f ${homeScript} ]; then /bin/sh ${homeScript} || :;"
      "else ${drain}; fi"
    ];

  mkManagedHook = command: {
    type = "command";
    inherit command;
    timeout = 10;
  };

  # Event -> whether Orca registers it with matcher "*". Orca gates each
  # event on the installed Claude Code version; this is the full set for
  # Claude Code >= 2.1.261 (SessionEnd is the newest; Elicitation and
  # ElicitationResult need >= 2.1.63).
  claudeEvents = {
    SessionStart = false;
    SessionEnd = false;
    UserPromptSubmit = false;
    Stop = false;
    StopFailure = false;
    SubagentStart = false;
    SubagentStop = false;
    TeammateIdle = false;
    PreToolUse = true;
    PostToolUse = true;
    PostToolUseFailure = true;
    PermissionRequest = true;
    PostCompact = false;
    Elicitation = true;
    ElicitationResult = true;
  };

  codexEvents = [
    "SessionStart"
    "UserPromptSubmit"
    "PreToolUse"
    "PermissionRequest"
    "PostToolUse"
    "SubagentStart"
    "SubagentStop"
    "Stop"
    "Interrupt"
  ];

  mkIntegrationOption = name: {
    enable = lib.mkEnableOption "Orca's ${name} integration" // {
      description = ''
        Whether to register Orca's ${name} status hooks declaratively in
        the harness configuration managed by Home Manager. The hook
        commands invoke Orca-owned launcher scripts under
        {file}`~/.orca/agent-hooks/` and are silent no-ops until the
        Orca app has written them.
      '';
    };
  };
in
{
  options.programs.orca = {
    enable = lib.mkEnableOption "Orca, the agent development environment";

    package = lib.mkOption {
      type = lib.types.nullOr lib.types.package;
      default = pkgs.callPackage ../packages/orca.nix { };
      defaultText = lib.literalExpression "pkgs.callPackage ../packages/orca.nix { }";
      description = "Orca package to install. Set to null to configure integrations without installing Orca.";
    };

    integrations = {
      claude = mkIntegrationOption "Claude Code";
      codex = mkIntegrationOption "Codex";
    };
  };

  config = lib.mkIf cfg.enable {
    home.packages = lib.optional (cfg.package != null) cfg.package;

    programs.claude-code.settings.hooks = lib.mkIf cfg.integrations.claude.enable (
      lib.mapAttrs (
        event: hasMatcher:
        lib.mkAfter [
          (
            lib.optionalAttrs hasMatcher { matcher = "*"; }
            // {
              hooks = [
                (mkManagedHook (if event == "PostCompact" then claudePostCompactHookCommand else claudeHookCommand))
              ];
            }
          )
        ]
      ) claudeEvents
    );

    programs.codex = lib.mkIf cfg.integrations.codex.enable {
      settings.features.hooks = true;
      hooks = lib.genAttrs codexEvents (
        _: lib.mkAfter [ { hooks = [ (mkManagedHook codexHookCommand) ]; } ]
      );
    };
  };
}
