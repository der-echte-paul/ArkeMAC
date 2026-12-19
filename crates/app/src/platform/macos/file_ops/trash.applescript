-- Finder owns the user's Trash, the authentication dialog and Put Back metadata.
on run argv
    set sourceFile to POSIX file (item 1 of argv)
    try
        with timeout of 3600 seconds
            tell application "Finder" to set trashedItem to delete sourceFile
        end timeout
    on error number -128
        return "cancel"
    end try
    -- Moving succeeded even when privacy settings prevent reading the new URL.
    try
        return "ok" & POSIX path of (trashedItem as alias)
    on error
        return "ok"
    end try
end run
