param([ValidateSet("gpui","tauri")]$Name)
$env:CK_SECOND='1'
$dest="fixtures/generated/input-$Name"
New-Item -ItemType Directory -ErrorAction Stop $dest | Out-Null
Copy-Item fixtures/generated/100/Book000/Page00000[01].md $dest
Start-Process -FilePath "$pwd/target/release/$(if($Name -eq "gpui"){"CheKakObs.exe"}else{"tauri-editor.exe"})" -ArgumentList $dest
