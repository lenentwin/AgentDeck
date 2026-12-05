Unicode true
Name "AgentDeck"
OutFile "..\dist\AgentDeck-Setup.exe"
InstallDir "$LOCALAPPDATA\Programs\AgentDeck"
RequestExecutionLevel user
SetCompressor /SOLID lzma

!include "MUI2.nsh"
!include "FileFunc.nsh"

!insertmacro MUI_PAGE_LICENSE "..\LICENSE"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Section "AgentDeck"
    SetShellVarContext current
    SetOutPath "$INSTDIR"
    File /oname=AgentDeck.exe "..\target\release\agentdeck.exe"
    File "${CRT_DIR}\msvcp140.dll"
    File "${CRT_DIR}\vcruntime140.dll"
    File "${CRT_DIR}\vcruntime140_1.dll"
    File "..\scripts\Install-Whisper.ps1"
    File "..\LICENSE"
    File "..\README.md"
    File "..\config.example.toml"
    SetOutPath "$INSTDIR\docs"
    File "..\docs\architecture.md"
    File "..\docs\providers.md"
    File "..\docs\validation.md"
    SetOutPath "$INSTDIR\voice"
    File "${WHISPER_DIR}\ggml-base.bin"
    File /oname=LICENSE-whisper.cpp.txt "licenses\whisper-cpp.txt"
    File /oname=LICENSE-whisper-model.txt "licenses\whisper-model.txt"
    SetOutPath "$INSTDIR\voice\Release"
    File "${WHISPER_DIR}\Release\whisper-cli.exe"
    File "${WHISPER_DIR}\Release\whisper.dll"
    File "${WHISPER_DIR}\Release\ggml.dll"
    File "${WHISPER_DIR}\Release\ggml-base.dll"
    File "${WHISPER_DIR}\Release\ggml-cpu.dll"
    File "${CRT_DIR}\msvcp140.dll"
    File "${CRT_DIR}\vcruntime140.dll"
    File "${CRT_DIR}\vcruntime140_1.dll"
    File "${OPENMP_DIR}\vcomp140.dll"
    SetOutPath "$INSTDIR"

    ${GetParameters} $R0
    ClearErrors
    ${GetOptions} $R0 "/PORTABLE" $R1
    IfErrors installed
    Goto done

installed:
    WriteUninstaller "$INSTDIR\Uninstall.exe"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AgentDeck" "DisplayName" "AgentDeck"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AgentDeck" "Publisher" "AgentDeck contributors"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AgentDeck" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AgentDeck" "UninstallString" '"$INSTDIR\Uninstall.exe"'
    WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AgentDeck" "NoModify" 1
    WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AgentDeck" "NoRepair" 1
    SetOutPath "$DOCUMENTS\AgentDeck Projects"
    CreateShortcut "$SMPROGRAMS\AgentDeck.lnk" "$INSTDIR\AgentDeck.exe"
done:
SectionEnd

Section "Uninstall"
    SetShellVarContext current
    Delete "$SMPROGRAMS\AgentDeck.lnk"
    Delete "$INSTDIR\AgentDeck.exe"
    Delete "$INSTDIR\msvcp140.dll"
    Delete "$INSTDIR\vcruntime140.dll"
    Delete "$INSTDIR\vcruntime140_1.dll"
    Delete "$INSTDIR\Install-Whisper.ps1"
    Delete "$INSTDIR\LICENSE"
    Delete "$INSTDIR\README.md"
    Delete "$INSTDIR\config.example.toml"
    Delete "$INSTDIR\docs\architecture.md"
    Delete "$INSTDIR\docs\providers.md"
    Delete "$INSTDIR\docs\validation.md"
    RMDir "$INSTDIR\docs"
    Delete "$INSTDIR\voice\Release\whisper-cli.exe"
    Delete "$INSTDIR\voice\Release\whisper.dll"
    Delete "$INSTDIR\voice\Release\ggml.dll"
    Delete "$INSTDIR\voice\Release\ggml-base.dll"
    Delete "$INSTDIR\voice\Release\ggml-cpu.dll"
    Delete "$INSTDIR\voice\Release\msvcp140.dll"
    Delete "$INSTDIR\voice\Release\vcruntime140.dll"
    Delete "$INSTDIR\voice\Release\vcruntime140_1.dll"
    Delete "$INSTDIR\voice\Release\vcomp140.dll"
    RMDir "$INSTDIR\voice\Release"
    Delete "$INSTDIR\voice\ggml-base.bin"
    Delete "$INSTDIR\voice\LICENSE-whisper.cpp.txt"
    Delete "$INSTDIR\voice\LICENSE-whisper-model.txt"
    RMDir "$INSTDIR\voice"
    Delete "$INSTDIR\Uninstall.exe"
    DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AgentDeck"
    RMDir "$INSTDIR"
SectionEnd
