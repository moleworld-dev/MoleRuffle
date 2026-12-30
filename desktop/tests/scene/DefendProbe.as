package {
    import flash.display.Loader;
    import flash.display.MovieClip;
    import flash.events.Event;
    import flash.net.URLRequest;
    public class DefendProbe extends MovieClip {
        private var loader:Loader = new Loader();
        private var clip:MovieClip;
        public function DefendProbe() {
            addChild(loader);
            loader.contentLoaderInfo.addEventListener(Event.COMPLETE, loaded);
            loader.load(new URLRequest("defend.swf"));
        }
        private function loaded(e:Event):void {
            var childClass:Class = loader.contentLoaderInfo.applicationDomain.getDefinition("defend_fla.Timeline_3") as Class;
            loader.contentLoaderInfo.sharedEvents.addEventListener("moleBone", restored);
            clip = new childClass();
            trace("detached=" + (clip.parent == null) + " owner=" + (clip.loaderInfo === loader.contentLoaderInfo));
        }
        private function restored(e:Event):void {
            trace("moleBone");
        }
    }
}
