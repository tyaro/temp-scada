# How Excel shows a CSV of the lists when it is opened as it is. Needs Excel;
# starts one of its own and ends only that one.
param([Parameter(Mandatory)][string]$Path, [int]$Rows = 10)
$excel = New-Object -ComObject Excel.Application
try {
  $excel.Visible = $false
  $excel.DisplayAlerts = $false
  $book = $excel.Workbooks.Open((Resolve-Path $Path).Path, 0, $true)
  $sheet = $book.Worksheets.Item(1)
  "used: $($sheet.UsedRange.Rows.Count) x $($sheet.UsedRange.Columns.Count)"
  foreach ($row in 1..$Rows) {
    $cells = foreach ($column in 1..11) {
      $cell = $sheet.Cells.Item($row, $column)
      [ordered]@{ text = $cell.Text; value = $cell.Value2; formula = $cell.HasFormula }
    }
    $cells | ConvertTo-Json -Compress
  }
  $book.Close($false)
} finally {
  $excel.Quit()
  $cell = $sheet = $book = $excel = $null
  [GC]::Collect()
  [GC]::WaitForPendingFinalizers()
}
