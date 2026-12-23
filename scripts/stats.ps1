function Show-Sample($name,$values){
 $x=@($values|ForEach-Object {[double]$_}|Sort-Object)
 $n=$x.Count
 if(!$n){return}
 "$name n=$n median=$(($x[[math]::Floor(($n-1)/2)]+$x[[math]::Floor($n/2)])/2) p95=$($x[[math]::Ceiling($n*0.95)-1])"
}
$dir='docs/benchmarks'
foreach($a in 'tauri','gpui'){
 $data=Import-Csv $dir/windows.csv|Where-Object {$_.app -eq $a -and $_.pair -ne '0'}
 Show-Sample "$a ms" $data.ms
 Show-Sample "$a root" $data.root
 Show-Sample "$a tree" $data.tree
 if(Test-Path "$dir/$a-tabs.csv"){Show-Sample "$a tabs us" (Get-Content "$dir/$a-tabs.csv")}
}
Import-Csv "$dir/repeat.csv" -Header op,file,us|Where-Object op -in open,save |Group-Object op,file |ForEach-Object { Show-Sample $_.Name $_.Group.us }
