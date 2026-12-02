function Wait-Result([scriptblock]$Probe, [string]$Failure, [int]$Seconds = 12) {
    $timer = [System.Diagnostics.Stopwatch]::StartNew()
    do {
        try {
            $value = & $Probe
            if ($null -ne $value -and $value -ne $false) { return $value }
        } catch [System.Windows.Automation.ElementNotAvailableException] {}
        Start-Sleep -Milliseconds 80
    } while ($timer.Elapsed.TotalSeconds -lt $Seconds)
    throw $Failure
}
function Find-Node([string]$Id) {
    $condition = [System.Windows.Automation.PropertyCondition]::new($automation::AutomationIdProperty, $Id)
    $root.FindFirst($scope, $condition)
}
function Need-Node([string]$Id) {
    Wait-Result { Find-Node $Id } "Missing UIA control $Id."
}
