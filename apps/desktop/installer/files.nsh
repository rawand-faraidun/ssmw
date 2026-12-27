; Offers SSMW under "Open with" for .sql and .sqlplan. The program that opens them now stays the one that does: Tauri's
; own way would take them over.

!macro SSMW_OFFER EXT NAME
	WriteRegStr SHCTX "Software\Classes\SSMW.${EXT}" "" "${NAME}"
	WriteRegStr SHCTX "Software\Classes\SSMW.${EXT}\DefaultIcon" "" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\",0"
	WriteRegStr SHCTX "Software\Classes\SSMW.${EXT}\shell\open\command" "" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\" $\"%1$\""
	WriteRegStr SHCTX "Software\Classes\.${EXT}\OpenWithProgids" "SSMW.${EXT}" ""
!macroend

!macro SSMW_TAKE_BACK EXT
	DeleteRegValue SHCTX "Software\Classes\.${EXT}\OpenWithProgids" "SSMW.${EXT}"
	DeleteRegKey SHCTX "Software\Classes\SSMW.${EXT}"
!macroend

; Explorer looks again (SHCNE_ASSOCCHANGED).
!macro SSMW_TELL_EXPLORER
	System::Call "shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)"
!macroend

!macro NSIS_HOOK_POSTINSTALL
	!insertmacro SSMW_OFFER "sql" "SQL script"
	!insertmacro SSMW_OFFER "sqlplan" "Execution plan"
	!insertmacro SSMW_TELL_EXPLORER
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
	!insertmacro SSMW_TAKE_BACK "sql"
	!insertmacro SSMW_TAKE_BACK "sqlplan"
	!insertmacro SSMW_TELL_EXPLORER
!macroend
