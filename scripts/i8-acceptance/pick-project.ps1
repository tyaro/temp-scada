# Only the native Open dialog owned by the disposable stock Editor process.
param([int]$EditorId,[string]$Project)
$ErrorActionPreference='Stop'
$exe=(Resolve-Path 'apps/banto-scada/src-tauri/target/release/banto-scada-desktop.exe').Path
$root=(Resolve-Path 'target').Path
if ((Get-Process -Id $EditorId).Path -ne $exe -or
    (Resolve-Path -LiteralPath $Project).Path -ne $Project -or
    [IO.Path]::GetRelativePath($root,$Project) -notmatch '^i8-webview-[a-zA-Z0-9]+\\process\.project\.json$') {throw 'Expected temporary Editor project'}
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class ProjectPicker {
[DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string cls, string name);
[DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr parent,int id);
[DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr SendMessage(IntPtr hwnd,int msg,IntPtr x,string text);
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hwnd,int msg,IntPtr x, IntPtr y);
}
"@
$ae=[Windows.Automation.AutomationElement]
$scope=[Windows.Automation.TreeScope]
$pidMatch=[Windows.Automation.PropertyCondition]::new($ae::ProcessIdProperty,$EditorId)
foreach($attempt in 1..80) {
    $windows=$ae::RootElement.FindAll($scope::Children,$pidMatch)
    foreach($owner in $windows) {
        if ($owner.Current.ClassName -ne 'Tauri Window') {continue}
        $w=$owner.FindFirst($scope::Descendants,[Windows.Automation.PropertyCondition]::new($ae::ClassNameProperty,"#32770"))
        if (!$w -or $w.Current.ProcessId -ne $EditorId -or $w.Current.Name -ne 'Project を開く') {continue}
        $dialog=[IntPtr]$w.Current.NativeWindowHandle
        if (!$dialog) {continue}
        $entry=[ProjectPicker]::FindWindowEx($dialog,[IntPtr]::Zero,"ComboBoxEx32",$null)
        if (!$entry) {continue}
        $combo=[ProjectPicker]::FindWindowEx($entry,[IntPtr]::Zero,"ComboBox",$null)
        if (!$combo) {continue}
        $edit=[ProjectPicker]::FindWindowEx($combo,[IntPtr]::Zero,"Edit",$null)
        $ok=[ProjectPicker]::GetDlgItem($dialog,1)
        if (!$edit -or !$ok) {continue}
        $set=[ProjectPicker]::SendMessage($edit,12,[IntPtr]::Zero,$Project)
        if (!$set) {throw "Could not populate test path"}
        if (![ProjectPicker]::PostMessage($ok,245,[IntPtr]::Zero,[IntPtr]::Zero)) {throw 'Could not confirm'}
        return
    }
    Start-Sleep -Milliseconds 150
}
throw 'Project file dialog not found'
