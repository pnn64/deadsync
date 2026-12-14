-- Reduced from IIDX-Tony's Inner Receptor.lua. The actor file reads the
-- loading player's preferred mods once, then every command closes over it.
local Reverse = string.find(GAMESTATE:GetPlayerState(Var "Player"):GetPlayerOptionsString("ModsLevel_Preferred"), "Reverse");
local t =
	Def.ActorFrame {

	Def.Sprite {
		Texture="_staticbg_inner";
		Frame0000=0;
		InitCommand=function(self)
			if Reverse then
				self:valign(1):zoomy(SCREEN_HEIGHT)
			else
				self:valign(1):zoomy(SCREEN_HEIGHT):addrotationz(180)
			end
		end
	};
	Def.Sprite {
		Texture="a";
		Frame0000=0;
		Delay0000=1;
		InitCommand=function(self)
			if Reverse then
				self:valign(1):diffusealpha(0)
			else
				self:valign(1):diffusealpha(0):addrotationz(180)
			end
		end,
		PressCommand=NOTESKIN:GetMetricA('ReceptorPressLight', 'PressCommand');
		LiftCommand=NOTESKIN:GetMetricA('ReceptorPressLight', 'LiftCommand');
		NoneCommand=NOTESKIN:GetMetricA('ReceptorArrow', 'NoneCommand');
	};
	Def.Sprite {
		Texture="_Down Receptor Go 4x1";
		Frame0000=0;
		Delay0000=0.2;
		Frame0001=1;
		Delay0001=0.2;
		Frame0002=2;
		Delay0002=0.2;
		Frame0003=3;
		Delay0003=0.4;
		InitCommand=function(self)
			self:stoptweening()
			self:effectclock('beat')
			if not Reverse then
				self:addrotationz(180)
			end
		end,
		NoneCommand=function(self)
			self:finishtweening()
			if Reverse then
				self:addy(10)
				self:linear(0.1)
				self:addy(-10)
			else
				self:addy(-10)
				self:linear(0.1)
				self:addy(10)
			end
		end,
		PressCommand = NOTESKIN:GetMetricA("ReceptorArrow", "PressCommand"),
		LiftCommand  = NOTESKIN:GetMetricA("ReceptorArrow", "LiftCommand"),
		W1Command 	 = NOTESKIN:GetMetricA("ReceptorArrow", "W1Command")
	};
};
return t;
