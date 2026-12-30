Var CompanionPromptMsg
Var CompanionRetryMsg

!macro CheckCompanionBinaryInUse uid exeName promptZh promptEn retryZh retryEn
  IfFileExists "$INSTDIR\${exeName}" 0 done_${uid}

  ${If} $LANGUAGE == 2052
    StrCpy $CompanionPromptMsg "${promptZh}"
    StrCpy $CompanionRetryMsg "${retryZh}"
  ${Else}
    StrCpy $CompanionPromptMsg "${promptEn}"
    StrCpy $CompanionRetryMsg "${retryEn}"
  ${EndIf}

  recheck_${uid}:
    !insertmacro RestartManager_StartSession $RestartManagerSession
    ${If} $RestartManagerSession == ""
      Goto done_${uid}
    ${EndIf}

    !insertmacro RestartManager_RegisterFile $RestartManagerSession "$INSTDIR\${exeName}"
    ${If} $0 <> 0
      !insertmacro RestartManager_EndSession $RestartManagerSession
      Goto done_${uid}
    ${EndIf}

    System::Call 'RSTRTMGR::RmGetList(p $RestartManagerSession, *i .r1, *i .r2, p 0, *i .r3) i .r0'
    ${If} $0 <> ${ERROR_MORE_DATA}
      !insertmacro RestartManager_EndSession $RestartManagerSession
      Goto done_${uid}
    ${EndIf}

    IntOp $0 $3 & ${RmRebootReasonPermissionDenied}
    ${If} $0 <> 0
      !insertmacro RestartManager_EndSession $RestartManagerSession
      IfSilent silent_abort_${uid} perm_ui_${uid}
      perm_ui_${uid}:
        MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$CompanionRetryMsg" IDRETRY recheck_${uid} IDCANCEL cancel_abort_${uid}
    ${EndIf}

    IfSilent do_kill_${uid} 0
    ${IfThen} $PassiveMode = 1 ${|} Goto do_kill_${uid} ${|}
    MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION "$CompanionPromptMsg" IDOK do_kill_${uid} IDCANCEL cancel_end_${uid}

  do_kill_${uid}:
    System::Call 'RSTRTMGR::RmShutdown(p $RestartManagerSession, i ${RmForceShutdown}, p 0) i .r0'
    !insertmacro RestartManager_EndSession $RestartManagerSession
    Sleep 300

    ; Re-verify in case a host app auto-restarted the companion process
    !insertmacro RestartManager_StartSession $RestartManagerSession
    ${If} $RestartManagerSession != ""
      !insertmacro RestartManager_RegisterFile $RestartManagerSession "$INSTDIR\${exeName}"
      ${If} $0 = 0
        System::Call 'RSTRTMGR::RmGetList(p $RestartManagerSession, *i .r1, *i .r2, p 0, *i .r3) i .r0'
        !insertmacro RestartManager_EndSession $RestartManagerSession
        ${If} $0 = ${ERROR_MORE_DATA}
          IfSilent silent_abort_${uid} retry_ui_${uid}
          retry_ui_${uid}:
            MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$CompanionRetryMsg" IDRETRY recheck_${uid} IDCANCEL cancel_abort_${uid}
        ${EndIf}
      ${Else}
        !insertmacro RestartManager_EndSession $RestartManagerSession
      ${EndIf}
    ${EndIf}
    Goto done_${uid}

  cancel_end_${uid}:
    !insertmacro RestartManager_EndSession $RestartManagerSession
  cancel_abort_${uid}:
    Abort "$CompanionRetryMsg"

  silent_abort_${uid}:
    !insertmacro WriteErrorToConsole "$CompanionRetryMsg$\n"
    Abort

  done_${uid}:
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro CheckCompanionBinaryInUse mcp_inst "voiceink-mcp.exe" \
    "检测到有外部程序正在占用 VoiceInk MCP 服务（voiceink-mcp.exe），通常是 AI 客户端（如 Antigravity）在后台保持连接。$\r$\n$\r$\n需要先停止该 MCP 进程才能继续：$\r$\n• 点击「确定」：自动停止正在运行的 MCP 进程并继续（完成后在 AI 客户端重连即可）$\r$\n• 点击「取消」：中止操作，手动停止后再试" \
    "Another program is currently using the VoiceInk MCP server (voiceink-mcp.exe), usually an AI client (such as Antigravity) keeping a background connection open.$\r$\n$\r$\nStop the MCP process before continuing:$\r$\n• Click OK to automatically stop it and continue (reconnect in your AI client afterwards)$\r$\n• Click Cancel to abort and stop it manually" \
    "仍有程序正在占用 voiceink-mcp.exe（可能已被 AI 客户端自动重启）。$\r$\n$\r$\n请先在 AI 客户端中关闭或断开 VoiceInk MCP 服务，然后点击「重试」继续，或点击「取消」中止。" \
    "voiceink-mcp.exe is still in use (it may have been automatically restarted by your AI client).$\r$\n$\r$\nPlease disable or disconnect VoiceInk MCP in your AI client, then click Retry to continue or Cancel to abort."

  !insertmacro CheckCompanionBinaryInUse cli_inst "voiceink-cli.exe" \
    "检测到有程序正在占用 VoiceInk 命令行工具（voiceink-cli.exe）。$\r$\n$\r$\n需要先停止该进程才能继续：$\r$\n• 点击「确定」：自动停止占用进程并继续$\r$\n• 点击「取消」：中止操作，手动停止后再试" \
    "Another program is currently using the VoiceInk CLI tool (voiceink-cli.exe).$\r$\n$\r$\nStop that process before continuing:$\r$\n• Click OK to automatically stop it and continue$\r$\n• Click Cancel to abort and stop it manually" \
    "仍有程序正在占用 voiceink-cli.exe。$\r$\n$\r$\n请先停止占用进程，然后点击「重试」继续，或点击「取消」中止。" \
    "voiceink-cli.exe is still in use.$\r$\n$\r$\nPlease stop the process using it, then click Retry to continue or Cancel to abort."
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro CheckCompanionBinaryInUse mcp_uninst "voiceink-mcp.exe" \
    "检测到有外部程序正在占用 VoiceInk MCP 服务（voiceink-mcp.exe），通常是 AI 客户端（如 Antigravity）在后台保持连接。$\r$\n$\r$\n需要先停止该 MCP 进程才能继续：$\r$\n• 点击「确定」：自动停止正在运行的 MCP 进程并继续（完成后在 AI 客户端重连即可）$\r$\n• 点击「取消」：中止操作，手动停止后再试" \
    "Another program is currently using the VoiceInk MCP server (voiceink-mcp.exe), usually an AI client (such as Antigravity) keeping a background connection open.$\r$\n$\r$\nStop the MCP process before continuing:$\r$\n• Click OK to automatically stop it and continue (reconnect in your AI client afterwards)$\r$\n• Click Cancel to abort and stop it manually" \
    "仍有程序正在占用 voiceink-mcp.exe（可能已被 AI 客户端自动重启）。$\r$\n$\r$\n请先在 AI 客户端中关闭或断开 VoiceInk MCP 服务，然后点击「重试」继续，或点击「取消」中止。" \
    "voiceink-mcp.exe is still in use (it may have been automatically restarted by your AI client).$\r$\n$\r$\nPlease disable or disconnect VoiceInk MCP in your AI client, then click Retry to continue or Cancel to abort."

  !insertmacro CheckCompanionBinaryInUse cli_uninst "voiceink-cli.exe" \
    "检测到有程序正在占用 VoiceInk 命令行工具（voiceink-cli.exe）。$\r$\n$\r$\n需要先停止该进程才能继续：$\r$\n• 点击「确定」：自动停止占用进程并继续$\r$\n• 点击「取消」：中止操作，手动停止后再试" \
    "Another program is currently using the VoiceInk CLI tool (voiceink-cli.exe).$\r$\n$\r$\nStop that process before continuing:$\r$\n• Click OK to automatically stop it and continue$\r$\n• Click Cancel to abort and stop it manually" \
    "仍有程序正在占用 voiceink-cli.exe。$\r$\n$\r$\n请先停止占用进程，然后点击「重试」继续，或点击「取消」中止。" \
    "voiceink-cli.exe is still in use.$\r$\n$\r$\nPlease stop the process using it, then click Retry to continue or Cancel to abort."
!macroend