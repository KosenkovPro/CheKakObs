[CmdletBinding()]
param([Parameter(Mandatory)][string]$Directory)
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing
$rows=@(Import-Csv -LiteralPath (Join-Path $Directory 'windows.csv'))
if($rows.Count -ne 4 -or @($rows | Where-Object gridMedia -ne 'True').Count){throw 'Ожидались четыре снимка сценария GridMedia'}
# Check distinct fixture colours on a five-pixel grid. These are presence
# checks for both assets, independent of the theme and panel orientation.
foreach($prefix in '','restored-'){
    foreach($width in 1024,1600){
        $path=Join-Path $Directory "$prefix$width.png"
        $bmp=[Drawing.Bitmap]::new($path)
        try{
            if($bmp.Width -ne $width -or $bmp.Height -ne 800){throw "Неверный размер $path"}
            $plot=0
            $sun=0
            for($y=3;$y -lt $bmp.Height;$y+=5){
                for($x=286;$x -lt $bmp.Width;$x+=5){
                    $rgb=$bmp.GetPixel($x,$y).ToArgb() -band 0xffffff
                    if($rgb -eq 0x263954){$plot++}
                    if($rgb -eq 0xffd391){$sun++}
                }
            }
            if($plot -lt 100 -or $sun -lt 10){throw "Проверьте Схема.svg ($plot) и Рельеф.svg ($sun) в $path"}
            [pscustomobject]@{File=$path;Plot=$plot;Sun=$sun}
        }finally{$bmp.Dispose()}
    }
}
