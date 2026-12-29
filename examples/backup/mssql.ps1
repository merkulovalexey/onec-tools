# Копия базы MS SQL для backup в v8tool.yml:
#   backup: { command: "powershell -NoProfile -File mssql.ps1 -Server localhost -Database app_test -Dir D:\\backup" }
# Вход — от имени пользователя Windows. Каталог должен быть доступен службе MS SQL.
param(
    [Parameter(Mandatory)] [string] $Server,
    [Parameter(Mandatory)] [string] $Database,
    [Parameter(Mandatory)] [string] $Dir
)
$file = Join-Path $Dir ("{0}-{1:yyyyMMdd-HHmmss}.bak" -f $Database, (Get-Date))
$name = $Database.Replace(']', ']]')
$path = $file.Replace("'", "''")
# COPY_ONLY не нарушает вашу обычную цепочку копий.
$sql = "BACKUP DATABASE [$name] TO DISK = N'$path' WITH COPY_ONLY, CHECKSUM, INIT; " +
       "RESTORE VERIFYONLY FROM DISK = N'$path' WITH CHECKSUM;"
# -b: ошибка SQL даёт ненулевой код выхода.
sqlcmd -S $Server -E -b -Q $sql
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
Write-Output "Копия: $file"
