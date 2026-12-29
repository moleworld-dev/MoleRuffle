package {
    import flash.display.MovieClip;
    import flash.events.Event;
    import flash.events.EventDispatcher;
    public class Map_10015 extends MovieClip {
        public function listen(bus:EventDispatcher):void {
            bus.addEventListener("identyCredit", handle);
            bus.addEventListener("doTask550", handle);
        }
        private function handle(e:Event):void { trace(e.type); }
    }
}
