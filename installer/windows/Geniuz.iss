; Geniuz Free for Windows — Inno Setup installer script
;
; Per-user install only. Memory is per-user by design (your memories aren't
; your colleague's memories), and per-user install sidesteps the all-users
; ambiguity where the installer can't pre-create per-user data dirs for
; users who haven't logged in yet.
;
; The user picks the data directory (memory.db location) during install.
; Default: %USERPROFILE%\.geniuz. The installer creates the chosen dir in
; user context (no sandbox restriction) and grants ALL APPLICATION PACKAGES
; write access — so when sandboxed Claude Desktop later launches geniuz as
; a child process, it can read/write the database without a sandbox-denied
; mkdir failure.

#define MyAppName "Geniuz"
#define MyAppVersion "5.6.1"
#define MyAppPublisher "Managed Ventures LLC"
#define MyAppURL "https://geniuz.life"
#define MyAppExeName "geniuz.exe"
#define MyAppTrayExeName "geniuz-dashboard.exe"
#define MyAppDescription "Your AI remembers now."
; On the last page, and taken from it where Claude Desktop was not given Geniuz.
#define RestartClaude "If Claude Desktop is open, restart it so it can use Geniuz: right-click the Claude icon near the clock, choose Quit, then open Claude again."

[Setup]
AppId={{B0EA9F1E-5C2C-4C1B-9F4A-7D3E1B2C9A7E}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}
AppUpdatesURL={#MyAppURL}
AppComments={#MyAppDescription}
; Version resource embedded in Setup.exe itself — drives Windows Explorer's
; right-click → Properties → Details and Programs & Features' version column.
; Separate from AppVersion which only affects the wizard's displayed strings.
VersionInfoVersion={#MyAppVersion}
VersionInfoProductVersion={#MyAppVersion}
VersionInfoProductName={#MyAppName}
VersionInfoCompany={#MyAppPublisher}
VersionInfoDescription={#MyAppName} {#MyAppVersion} Setup
VersionInfoCopyright=Copyright (C) 2026 {#MyAppPublisher}
DefaultDirName={localappdata}\Programs\Geniuz
DefaultGroupName=Geniuz
DisableProgramGroupPage=yes
; Per-user install only — no admin elevation, no all-users option.
PrivilegesRequired=lowest
; Programs started after the install, a new terminal among them, get the PATH and the
; GENIUZ_HOME written below without signing in again.
ChangesEnvironment=yes
; A log in %TEMP% every time, not only with /LOG: it holds why a first folder was not
; moved, which the last page says in one sentence.
SetupLogging=yes
OutputDir=output
OutputBaseFilename=Geniuz-Setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; Windows 11 only. Win10 build 22000 is Win11 RTM — anything lower is Win10
; or earlier. Hard-blocks at install-start so the user gets a clear
; "requires Windows 11" message before any files touch disk. Win10 support
; is archived as a commercial-customer recipe at installer/windows/saved-for-later/README.md.
MinVersion=10.0.22000
UninstallDisplayName={#MyAppName}
; The uninstaller is a program of its own, which Setup writes as unins000.exe. For a release
; (ISCC /DRelease) the compiler puts a copy in output\ to be signed, and packs the signed one.
#ifdef Release
SignedUninstaller=yes
#endif
UninstallDisplayIcon={app}\Geniuz.ico
SetupIconFile=Geniuz.ico
; Branded wizard page images (Geniuz logo on white).
; WizardImageFile is shown on the welcome + finish pages (164x314 portrait).
; WizardSmallImageFile is shown in the top-right of other pages (55x58).
WizardImageFile=WizardImage.bmp
WizardSmallImageFile=WizardSmallImage.bmp

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Messages]
; Claude Desktop reads its MCP servers only when it starts, and closing its
; window leaves it running in the tray, so say how to restart it for real.
FinishedLabel=Setup has finished installing [name] on your computer.%n%n{#RestartClaude}
; The page with the one box (see [Tasks]).
WizardSelectTasks=My memory
SelectTasksDesc=Move it in with your other folders?
SelectTasksLabel2=An older Geniuz kept its first folder, My memory, apart from your other folders. Setup can move it in with them. A backup is made first, and every memory stays the same.%n%nDo you use this same memory folder on another computer? Then clear the box until Geniuz there is 5.3.1 or later.
FinishedLabelNoIcons=Setup has finished installing [name] on your computer.%n%n{#RestartClaude}

[Tasks]
; Asked only where the chosen memory folder has a first folder to move. Ticked: it is
; what nearly everyone wants, and what a silent install does. Cleared, it stays cleared
; at the next upgrade. Silent, it is cleared with /MERGETASKS="!movefirst".
; It is the only task, so the page's own words (see [Messages]) explain it.
Name: "movefirst"; \
  Description: "Move My memory in with your other folders (recommended)"; \
  Check: FirstFolderAtRoot

[Files]
Source: "geniuz.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "geniuz-embed.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "geniuz-dashboard.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "Geniuz.ico"; DestDir: "{app}"; Flags: ignoreversion

[Dirs]
; Create the user-chosen data directory in user context (no sandbox issue).
Name: "{code:GetDataDir}"

[Registry]
; Add install dir to user PATH (only if not already present).
Root: HKCU; Subkey: "Environment"; ValueType: expandsz; ValueName: "Path"; \
  ValueData: "{olddata};{app}"; \
  Check: NeedsAddPath('{app}')
; Persist the user's data directory choice as an environment variable.
; This lets the CLI (from any future shell) and external tools discover
; where memories live without parsing the Claude Desktop config.
Root: HKCU; Subkey: "Environment"; ValueType: expandsz; ValueName: "GENIUZ_HOME"; \
  ValueData: "{code:GetDataDir}"
; Autostart the tray at login so Geniuz is an ambient presence — visible
; immediately when the user signs in, without having to launch anything.
; HKCU so it's per-user and no admin elevation needed.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; \
  ValueType: string; ValueName: "Geniuz"; \
  ValueData: """{app}\{#MyAppTrayExeName}"""; \
  Flags: uninsdeletevalue

[Icons]
; Start Menu entry — opens the tray if it's not running, otherwise harmless.
; Users who quit the tray can re-launch from here.
Name: "{userprograms}\Geniuz"; Filename: "{app}\{#MyAppTrayExeName}"; \
  IconFilename: "{app}\Geniuz.ico"; Comment: "{#MyAppDescription}"

[UninstallRun]
; Take Geniuz's entry out of Claude Desktop's config, while the program that can do it is
; still here. Left in, Claude goes on trying to start a program that is gone.
Filename: "{app}\{#MyAppExeName}"; Parameters: "mcp uninstall"; \
  Flags: runhidden waituntilterminated; RunOnceId: "ClaudeDesktopEntry"

[UninstallDelete]
; (The window's web data is cleared in CurUninstallStepChanged, which can wait for it.)
Type: dirifempty; Name: "{app}"

[Run]
; Grant ALL APPLICATION PACKAGES (S-1-15-2-1) read+write on the data dir.
; Without this, sandboxed Claude Desktop can launch geniuz.exe but the
; child can't access the database file → "Geniuz Disconnected" in Claude.
; (OI)(CI)F = object inherit + container inherit + full control on contents.
Filename: "{sys}\icacls.exe"; \
  Parameters: "{code:GetQuotedDataDir} /grant ""*S-1-15-2-1:(OI)(CI)M"""; \
  StatusMsg: "Granting sandboxed apps access to memory folder..."; \
  Flags: runhidden

; Claude Desktop is given Geniuz in ConnectClaude below, which reads the answer.

; Launch the tray immediately so the user sees Geniuz appear as soon as
; the installer finishes — not on next login. `nowait` because the tray
; runs continuously; we don't want to block the installer.
Filename: "{app}\{#MyAppTrayExeName}"; \
  Description: "Launch Geniuz now"; \
  Flags: postinstall nowait skipifsilent

[Code]
var
  DataDirPage: TInputDirWizardPage;
  FirstFolderNote: String;
  ClaudeNote: String;
  ClaudeAdded: Boolean;

// >>> earlier folder
function ExpandEnvironmentStrings(lpSrc: String; lpDst: String; nSize: DWORD): DWORD;
  external 'ExpandEnvironmentStringsW@kernel32.dll stdcall';

// A value as Windows hands it to a program: each %NAME% that names a variable of this
// session is replaced, and anything else stays as written, a lone % in a folder's
// name included. Windows itself does the reading; on any failure the value is
// returned as it came.
function Expanded(const Value: String): String;
var
  Buffer: String;
  Size: Integer;
begin
  Result := Value;
  if Pos('%', Value) = 0 then exit;
  Size := ExpandEnvironmentStrings(Value, #0, 0);
  if Size <= 0 then exit;
  SetLength(Buffer, Size);
  if ExpandEnvironmentStrings(Value, Buffer, Size) = 0 then exit;
  // The count includes the zero that ends the text.
  Result := Copy(Buffer, 1, Size - 1);
end;

// A folder Geniuz can use is a full path: a drive and a root (C:\...), or a share
// (\\server\...). Geniuz refuses any other GENIUZ_HOME when it starts.
function IsFullPath(const S: String): Boolean;
begin
  Result := (Length(S) >= 3) and
    (((S[2] = ':') and ((S[3] = '\') or (S[3] = '/'))) or (Copy(S, 1, 2) = '\\'));
end;

// The folder already chosen, or '' when nothing says. Own is this person's own
// GENIUZ_HOME as the registry holds it: an earlier install wrote it there, and it is
// current even when the installer is started from a session older than it. Session
// is what this installer was started with, which also carries a value set for the
// whole computer or for one command prompt. One that is not a full path is passed
// over: offered, it would be written back as the folder, and Geniuz would not start.
function EarlierFolder(const Own, Session: String): String;
begin
  Result := Trim(Expanded(Trim(Own)));
  if not IsFullPath(Result) then
    Result := Trim(Session);
  if not IsFullPath(Result) then
    Result := '';
end;
// <<< earlier folder

procedure InitializeWizard;
var
  Own: string;
begin
  DataDirPage := CreateInputDirPage(
    wpSelectDir,
    'Memory location',
    'Where should Geniuz keep your memories?',
    'Geniuz keeps your memories — and the embedding model that searches them — in this folder.' + #13#10 + #13#10 +
    'The default works for most people. You can change it to any folder you have rights to write, on another drive for example. Choose one on this computer, not one that a cloud service keeps in sync: syncing a folder while Geniuz writes in it can lose memories. Choosing another folder does not move the memories you already have.' + #13#10 + #13#10 +
    'You can change this later by editing the GENIUZ_HOME environment variable.',
    False, ''
  );
  DataDirPage.Add('');
  // Inno Setup has no {userprofile} constant; use the env-var expansion syntax.
  DataDirPage.Values[0] := ExpandConstant('{%USERPROFILE}\.geniuz');
  // An upgrade or a reinstall keeps the folder already chosen. Offering the default
  // again would replace it (in a silent install, without a question): this installer
  // writes the page's folder as the person's own GENIUZ_HOME, which wins over one set
  // for the whole computer, and Claude and the dashboard would then read and keep in a
  // new, empty folder while every earlier memory sat in the old one.
  if not RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'GENIUZ_HOME', Own) then
    Own := '';
  Own := EarlierFolder(Own, GetEnv('GENIUZ_HOME'));
  if Own <> '' then
    DataDirPage.Values[0] := Own;
end;

function GetDataDir(Param: string): string;
begin
  Result := DataDirPage.Values[0];
end;

// A path as one argument of a command line. A backslash before the closing quote would make
// that quote part of the path, as in "D:\", so it is written twice there.
function Quoted(const Path: String): String;
begin
  Result := '"' + Path;
  if (Path <> '') and (Path[Length(Path)] = '\') then Result := Result + '\';
  Result := Result + '"';
end;

function GetQuotedDataDir(Param: string): string;
begin
  Result := Quoted(GetDataDir(''));
end;

function NeedsAddPath(Param: string): Boolean;
var
  OrigPath: string;
begin
  if not RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', OrigPath) then
  begin
    Result := True;
    exit;
  end;
  // Inno doesn't expand constants in a Check parameter, so {app} arrives as written.
  // Treat case-insensitively, match exact entry boundaries
  Result := Pos(';' + LowerCase(ExpandConstant(Param)) + ';', ';' + LowerCase(OrigPath) + ';') = 0;
end;

// >>> first folder
function SetEnvironmentVariable(lpName, lpValue: String): BOOL;
  external 'SetEnvironmentVariableW@kernel32.dll stdcall';

// Whether the chosen memory folder has a memory.db at its root: a first folder not moved
// yet. (The command looks closer, and says so where there is nothing to do.)
function FirstFolderAtRoot: Boolean;
begin
  Result := FileExists(AddBackslash(GetDataDir('')) + 'memory.db');
end;

// What the person is told about the first folder, from what `folder move-first --json`
// answered; '' where there was nothing to move. Read from its data, not its sentences
// (a test beside the command holds the form looked for here). A quote inside a name or a
// path is escaped there, so neither can pass for the data. With no answer at all, a
// folder still at the root is the sign that there was one to move.
function FirstFolderSaid(const Answer: String; const AtRoot: Boolean): String;
begin
  if Pos('"outcome": "moved"', Answer) > 0 then
  begin
    if Pos('"made_by_an_older_geniuz": true', Answer) > 0 then
      Result := 'A folder left by an older Geniuz is now together with your other folders. A backup was made first.'
    else
      Result := 'Your first folder is now together with your other folders. A backup was made first.';
  end
  else if (Pos('"outcome": "nothing_to_move"', Answer) > 0) or
    (Pos('"outcome": "already_moved"', Answer) > 0) or
    (Pos('"outcome": "set_aside"', Answer) > 0) then
    Result := ''
  else if (Pos('"outcome": "refused"', Answer) = 0) and not AtRoot then
    Result := ''
  else
    Result := 'My memory is still in its old place. Nothing is lost, and it works as before. The next update will try again.';
end;

// Give the first folder of a Geniuz before 5.3.1 a directory of its own. On Windows an
// older Geniuz has to be out of the way for that, and here it is: its programs have been
// stopped and replaced, and the new window has not been started. The command backs the
// folder up first, and refuses where it can't move it. Whatever it answers, the install
// goes on: Geniuz works with the folder in either place.
//
// GENIUZ_HOME is set for this installer, and so for what it starts from here on, the
// window at the end included: the value written to the registry reaches only programs
// started from a session that has read it since.
function MoveFirstFolder(const Exe, Home: String; const Asked: Boolean): String;
var
  Output: TExecOutput;
  ResultCode, I: Integer;
  Answer, Root: String;
begin
  Answer := '';
  Root := AddBackslash(Home) + 'memory.db';
  if not SetEnvironmentVariable('GENIUZ_HOME', Home) then
  begin
    // Without it the command would look in the default folder, which may not be the one.
    Log('First folder: GENIUZ_HOME could not be set, so the move was not tried.');
    if Asked then Result := FirstFolderSaid(Answer, FileExists(Root)) else Result := '';
    exit;
  end;
  if not Asked then
  begin
    // Nothing to move, or the box was cleared. `geniuz folder list` still says so.
    Log('First folder: the move was not asked for.');
    Result := '';
    exit;
  end;
  try
    if ExecAndCaptureOutput(Exe, 'folder move-first --json', '', SW_HIDE, ewWaitUntilTerminated, ResultCode, Output) then
    begin
      for I := 0 to GetArrayLength(Output.StdOut) - 1 do
      begin
        Log('First folder: ' + Output.StdOut[I]);
        Answer := Answer + Output.StdOut[I] + #10;
      end;
      for I := 0 to GetArrayLength(Output.StdErr) - 1 do
        Log('First folder (stderr): ' + Output.StdErr[I]);
      Log(Format('First folder: the command ended with %d.', [ResultCode]));
    end
    else
      Log('First folder: the command did not start: ' + SysErrorMessage(ResultCode));
  except
    Log('First folder: ' + GetExceptionMessage);
  end;
  Result := FirstFolderSaid(Answer, FileExists(Root));
  if Result <> '' then
    Log('First folder, said: ' + Result);
end;

// The last page's words, changed. The box that starts Geniuz makes room for them.
procedure ChangeLastPage(const Words: String);
var
  Before: Integer;
begin
  Before := WizardForm.FinishedLabel.Height;
  WizardForm.FinishedLabel.Caption := Words;
  WizardForm.AdjustLabelHeight(WizardForm.FinishedLabel);
  Before := WizardForm.FinishedLabel.Height - Before;
  WizardForm.RunList.Top := WizardForm.RunList.Top + Before;
  WizardForm.RunList.Height := WizardForm.RunList.Height - Before;
end;

// What was done with the first folder, said on the last page before "Click Finish", after
// which nobody reads on. A silent install has no pages: it is in its log (/LOG) all the same.
procedure ShowOnLastPage(const Note: String);
var
  Words, Last: String;
begin
  if Note = '' then exit;
  Words := WizardForm.FinishedLabel.Caption;
  Last := SetupMessage(msgClickFinish);
  if StringChangeEx(Words, Last, Note + #13#10#13#10 + Last, True) = 0 then
    Words := Words + #13#10#13#10 + Note;
  ChangeLastPage(Words);
end;
// <<< first folder

// >>> claude desktop
// What the person is told of Claude Desktop, from what `mcp install --json` answered; ''
// where it was given Geniuz, and where there is no Claude Desktop. Read from its data, not
// its sentences (a test beside the command holds the form looked for here). A quote inside
// a path or a reason is escaped there, so neither can pass for the data.
//
// Said for somebody who has never seen a settings file. What happened, by file, is in the
// log; what to do is on the page named here (wiki/help.md), which sends people back to
// Setup, not to `geniuz mcp install`: Setup puts the chosen memory folder into the entry.
//
// A computer can have two settings files, the Windows Store's Claude and the other, and
// Setup can't tell which one this person's Claude reads. Where one was given Geniuz and one
// was not, the advice to restart stands, and the page is named beside it.
function ClaudeSaid(const Answer: String): String;
begin
  if Pos('"state": "written"', Answer) > 0 then
  begin
    if (Pos('"state": "leads_elsewhere"', Answer) > 0) or (Pos('"state": "not_added"', Answer) > 0) then
      Result := 'If you don''t see Geniuz in Claude after that, ask Claude to help. Tell it to read geniuz.life/help'
    else
      Result := '';
  end
  else if Pos('"state": "leads_elsewhere"', Answer) > 0 then
    Result := 'Claude already has a Geniuz connection that was set up by hand, so Setup left it alone. If you want this Geniuz in Claude too, ask Claude to help. Tell it to read geniuz.life/help'
  else if (Pos('"state": "not_added"', Answer) > 0) or (Pos('"state": "', Answer) = 0) then
    Result := 'Setup couldn''t connect Geniuz to Claude. Your memories are safe. Ask Claude to help. Tell it to read geniuz.life/help'
  else
    Result := '';
end;

// Give Claude Desktop its entry for Geniuz. GENIUZ_HOME goes with it: Claude, in its
// sandbox, doesn't get this person's own environment, so the folder has to stand in the
// entry itself. Whatever the command answers, the install goes on.
function ConnectClaude(const Exe, Home: String; var Added: Boolean): String;
var
  Output: TExecOutput;
  ResultCode, I: Integer;
  Answer: String;
begin
  Answer := '';
  try
    if ExecAndCaptureOutput(Exe, 'mcp install --json --env ' + Quoted('GENIUZ_HOME=' + Home), '', SW_HIDE, ewWaitUntilTerminated, ResultCode, Output) then
    begin
      for I := 0 to GetArrayLength(Output.StdOut) - 1 do
      begin
        Log('Claude Desktop: ' + Output.StdOut[I]);
        Answer := Answer + Output.StdOut[I] + #10;
      end;
      for I := 0 to GetArrayLength(Output.StdErr) - 1 do
        Log('Claude Desktop (stderr): ' + Output.StdErr[I]);
      Log(Format('Claude Desktop: the command ended with %d.', [ResultCode]));
    end
    else
      Log('Claude Desktop: the command did not start: ' + SysErrorMessage(ResultCode));
  except
    Log('Claude Desktop: ' + GetExceptionMessage);
  end;
  Added := Pos('"state": "written"', Answer) > 0;
  Result := ClaudeSaid(Answer);
  if Result <> '' then
    Log('Claude Desktop, said: ' + Result);
end;

// Said on the last page. Where no Claude Desktop here was given Geniuz, it stands in the
// place of the sentence that asks for a restart, which would do nothing.
procedure ShowClaudeOnLastPage(const Note: String; const Added: Boolean);
var
  Words: String;
begin
  if Note = '' then exit;
  Words := WizardForm.FinishedLabel.Caption;
  if not Added and (StringChangeEx(Words, '{#RestartClaude}', Note, True) > 0) then
    ChangeLastPage(Words)
  else
    ShowOnLastPage(Note);
end;
// <<< claude desktop

// Earlier installers added another PATH entry on every upgrade. Collapse those.
procedure CollapsePathEntries;
var
  Path, Entry: string;
begin
  if not RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', Path) then exit;
  Entry := ';' + ExpandConstant('{app}') + ';';
  Path := ';' + Path + ';';
  if Pos(Entry + Copy(Entry, 2, Length(Entry) - 1), Path) = 0 then exit;
  while Pos(Entry + Copy(Entry, 2, Length(Entry) - 1), Path) > 0 do
    StringChangeEx(Path, Entry + Copy(Entry, 2, Length(Entry) - 1), Entry, True);
  RegWriteExpandStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', Copy(Path, 2, Length(Path) - 2));
end;

// After the files are in place and the hidden [Run] steps are done; before the window
// is started from the last page.
procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep <> ssPostInstall then exit;
  WizardForm.StatusLabel.Caption := 'Connecting Claude Desktop...';
  ClaudeNote := ConnectClaude(ExpandConstant('{app}\{#MyAppExeName}'), GetDataDir(''), ClaudeAdded);
  if WizardIsTaskSelected('movefirst') then
    WizardForm.StatusLabel.Caption := 'Backing up My memory and moving it in with your other folders. A large one can take a while...';
  FirstFolderNote := MoveFirstFolder(ExpandConstant('{app}\{#MyAppExeName}'), GetDataDir(''), WizardIsTaskSelected('movefirst'));
  CollapsePathEntries;
end;

procedure CurPageChanged(CurPageID: Integer);
begin
  if CurPageID <> wpFinished then exit;
  ShowClaudeOnLastPage(ClaudeNote, ClaudeAdded);
  ShowOnLastPage(FirstFolderNote);
end;

// A running copy would lock the files this installer has to replace.
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ResultCode: Integer;
begin
  Exec('taskkill.exe', '/F /IM {#MyAppTrayExeName}', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Exec('taskkill.exe', '/F /IM geniuz.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Exec('taskkill.exe', '/F /IM geniuz-embed.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Result := '';
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  OrigPath: string;
  AppDir: string;
  NewPath: string;
  ResultCode: Integer;
  WebData: string;
  Tries: Integer;
begin
  if CurUninstallStep = usPostUninstall then
  begin
    // What the window's web view keeps for itself (its cache, and small choices such as
    // the order of the sidebar), in a directory it makes and names itself. Only that one:
    // the directory around it goes if nothing else is there, since a person can have put
    // something in it, memories too, and those stay wherever they are. The web view's own programs end a moment after the window that was
    // stopped above, and hold these files until then, so it is tried for a few seconds.
    // They are not stopped by name, which other apps' go by too, nor with everything the
    // window started (taskkill /T), which can be the person's browser.
    WebData := ExpandConstant('{localappdata}\com.managedventures.geniuz\EBWebView');
    Tries := 0;
    while DirExists(WebData) and (Tries < 20) do
    begin
      if not DelTree(WebData, True, True, True) then Sleep(250);
      Tries := Tries + 1;
    end;
    RemoveDir(ExpandConstant('{localappdata}\com.managedventures.geniuz'));
  end;
  if CurUninstallStep = usUninstall then
  begin
    AppDir := ExpandConstant('{app}');
    // Kill the running tray — otherwise we can't delete the running .exe
    // and the user has a lingering process after uninstall completes.
    // The tray binary is MyAppTrayExeName (geniuz-dashboard.exe); an earlier
    // name, geniuz-tray.exe, lingered here after the rename and left the
    // dashboard running through uninstall.
    Exec('taskkill.exe', '/F /IM {#MyAppTrayExeName}', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
    // Claude Desktop may be running geniuz.exe mcp serve. Left alone, the exe stays
    // behind and the old version keeps answering, with no uninstall entry.
    Exec('taskkill.exe', '/F /IM geniuz.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
    Exec('taskkill.exe', '/F /IM geniuz-embed.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
    // PATH cleanup
    if RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', OrigPath) then
    begin
      NewPath := OrigPath;
      StringChangeEx(NewPath, ';' + AppDir, '', True);
      StringChangeEx(NewPath, AppDir + ';', '', True);
      StringChangeEx(NewPath, AppDir, '', True);
      RegWriteExpandStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', NewPath);
    end;
    // Remove the GENIUZ_HOME pointer. We do NOT delete the data directory
    // itself — user memories survive uninstall by design.
    RegDeleteValue(HKEY_CURRENT_USER, 'Environment', 'GENIUZ_HOME');
  end;
end;
