local skin = {}

function skin.Load()
    local element = Var "Element"
    local actor_file = loadfile(NOTESKIN:GetPath("Down", element))
    if type(actor_file) == "function" then
        return actor_file(nil)
    end
    return Def.Sprite { Texture=NOTESKIN:GetPath("Down", element) }
end

return skin
