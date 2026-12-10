param(
    [Parameter(Mandatory=$true)][ValidateSet("list","invoke")][string]$Action,
    [Parameter(Mandatory=$true)][int]$ProcessId,
    [string]$Identifier = ""
)
$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
$root = [System.Windows.Automation.AutomationElement]::RootElement
$owner = [System.Windows.Automation.PropertyCondition]::new(
    [System.Windows.Automation.AutomationElement]::ProcessIdProperty, $ProcessId)
$windows = @($root.FindAll([System.Windows.Automation.TreeScope]::Children, $owner) |
    Where-Object { $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::Window -and -not $_.Current.IsOffscreen })
if ($windows.Count -eq 0) { [Console]::Error.WriteLine("No accessible test window"); exit 3 }
if ($windows.Count -ne 1) { throw "Expected exactly one accessible test window" }
$elements = $windows[0].FindAll([System.Windows.Automation.TreeScope]::Descendants,
    [System.Windows.Automation.Condition]::TrueCondition)
if ($elements.Count -gt 8192) { throw "Accessibility node budget exceeded" }
$rows = @()
$matches = @()
foreach ($element in $elements) {
    $current = $element.Current
    if ($current.ProcessId -ne $ProcessId -or [string]::IsNullOrEmpty($current.AutomationId)) { continue }
    $rows += @{id=$current.AutomationId;labels=@($current.Name);enabled=$current.IsEnabled;role=$current.ControlType.ProgrammaticName}
    if ($current.AutomationId -ceq $Identifier) { $matches += $element }
}
if ($Action -eq "invoke") {
    if ($matches.Count -ne 1 -or -not $matches[0].Current.IsEnabled) { throw "Missing, ambiguous, or disabled action" }
    $pattern = $matches[0].GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern)
    $pattern.Invoke()
    Write-Output "invoked"
} else {
    $focusedId = ""
    $focused = [System.Windows.Automation.AutomationElement]::FocusedElement
    if ($null -ne $focused -and $focused.Current.ProcessId -eq $ProcessId) {
        $focusedId = $focused.Current.AutomationId
    }
    ConvertTo-Json -InputObject @{pid=$ProcessId;nodes=@($rows);focused_id=$focusedId} -Depth 5 -Compress
}
